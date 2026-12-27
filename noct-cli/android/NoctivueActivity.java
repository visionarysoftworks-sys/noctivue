package org.noctivue.runtime;

import android.app.NativeActivity;
import android.graphics.Rect;
import android.os.Bundle;
import android.view.View;
import android.view.ViewGroup;
import android.view.ViewParent;
import android.view.accessibility.AccessibilityEvent;
import android.view.accessibility.AccessibilityManager;
import android.view.accessibility.AccessibilityNodeInfo;
import android.view.accessibility.AccessibilityNodeProvider;
import android.widget.FrameLayout;
import android.content.Context;
import android.content.pm.ActivityInfo;

import java.util.ArrayList;
import java.util.List;

public final class NoctivueActivity extends NativeActivity {
    private AccessibilityOverlay accessibilityOverlay;

    @Override
    protected void onCreate(Bundle savedInstanceState) {
        try {
            ActivityInfo activityInfo = getPackageManager().getActivityInfo(
                    getComponentName(), android.content.pm.PackageManager.GET_META_DATA);
            String libraryName = activityInfo.metaData.getString("android.app.lib_name");
            if (libraryName == null || libraryName.isEmpty()) {
                throw new IllegalStateException("NativeActivity library metadata is missing");
            }
            System.loadLibrary(libraryName);
        } catch (android.content.pm.PackageManager.NameNotFoundException error) {
            throw new IllegalStateException("Cannot load Noctivue native library metadata", error);
        }
        super.onCreate(savedInstanceState);
        View decor = getWindow().getDecorView();
        if (!(decor instanceof ViewGroup)) {
            throw new IllegalStateException("NativeActivity decor view cannot host accessibility");
        }
        accessibilityOverlay = new AccessibilityOverlay();
        ((ViewGroup) decor).addView(
                accessibilityOverlay,
                new FrameLayout.LayoutParams(
                        ViewGroup.LayoutParams.MATCH_PARENT,
                        ViewGroup.LayoutParams.MATCH_PARENT));
    }

    private final class AccessibilityOverlay extends View {
        private final AccessibilityProvider provider = new AccessibilityProvider(this);
        private String[] previousSnapshot;

        AccessibilityOverlay() {
            super(NoctivueActivity.this);
            setImportantForAccessibility(View.IMPORTANT_FOR_ACCESSIBILITY_YES);
            setFocusable(true);
            setClickable(false);
            setWillNotDraw(true);
        }

        @Override
        public AccessibilityNodeProvider getAccessibilityNodeProvider() {
            return provider;
        }

        @Override
        protected void onAttachedToWindow() {
            super.onAttachedToWindow();
            post(refreshAccessibility);
        }

        @Override
        protected void onDetachedFromWindow() {
            removeCallbacks(refreshAccessibility);
            super.onDetachedFromWindow();
        }

        private final Runnable refreshAccessibility = new Runnable() {
            @Override
            public void run() {
                String[] snapshot = nativeNodeData();
                if (snapshot != null && !java.util.Arrays.equals(previousSnapshot, snapshot)) {
                    previousSnapshot = snapshot.clone();
                    provider.onSnapshotChanged(snapshot);
                    AccessibilityEvent event = AccessibilityEvent.obtain(
                            AccessibilityEvent.TYPE_WINDOW_CONTENT_CHANGED);
                    event.setContentChangeTypes(
                            AccessibilityEvent.CONTENT_CHANGE_TYPE_SUBTREE);
                    event.setPackageName(getContext().getPackageName());
                    event.setSource(AccessibilityOverlay.this);
                    sendIfAccessibilityEnabled(AccessibilityOverlay.this, event);
                }
                postDelayed(this, 750);
            }
        };
    }

    private static void sendIfAccessibilityEnabled(View source, AccessibilityEvent event) {
        AccessibilityManager manager = (AccessibilityManager) source.getContext()
                .getSystemService(Context.ACCESSIBILITY_SERVICE);
        if (manager == null || !manager.isEnabled()) {
            return;
        }
        ViewParent parent = source.getParent();
        if (parent != null) {
            parent.requestSendAccessibilityEvent(source, event);
        }
    }

    private static final class AccessibilityProvider extends AccessibilityNodeProvider {
        private static final int FIELD_COUNT = 10;
        private final View host;
        private int accessibilityFocusedId = View.NO_ID;

        AccessibilityProvider(View host) {
            this.host = host;
        }

        private String[] snapshot() {
            String[] data = nativeNodeData();
            if (data == null || data.length % FIELD_COUNT != 0) {
                return new String[0];
            }
            return data;
        }

        private int nodeCount(String[] data) {
            return data.length / FIELD_COUNT;
        }

        void onSnapshotChanged(String[] data) {
            if (accessibilityFocusedId != View.NO_ID
                    && !containsNode(data, accessibilityFocusedId)) {
                accessibilityFocusedId = View.NO_ID;
            }
        }

        private boolean containsNode(String[] data, int id) {
            for (int i = 0; i < nodeCount(data); i++) {
                if (nodeId(data, i) == id) {
                    return true;
                }
            }
            return false;
        }

        private int fieldIndex(int nodeIndex, int field) {
            return nodeIndex * FIELD_COUNT + field;
        }

        private long nodeId(String[] data, int index) {
            return Long.parseLong(data[fieldIndex(index, 0)]);
        }

        @Override
        public AccessibilityNodeInfo createAccessibilityNodeInfo(int virtualViewId) {
            String[] data = snapshot();
            if (virtualViewId == View.NO_ID) {
                AccessibilityNodeInfo root = AccessibilityNodeInfo.obtain(host);
                root.setClassName(View.class.getName());
                root.setPackageName(host.getContext().getPackageName());
                root.setSource(host);
                root.setFocusable(false);
                for (int i = 0; i < nodeCount(data); i++) {
                    if (Long.parseLong(data[fieldIndex(i, 1)]) == 0) {
                        root.addChild(host, (int) nodeId(data, i));
                    }
                }
                return root;
            }

            for (int i = 0; i < nodeCount(data); i++) {
                if (nodeId(data, i) != virtualViewId) {
                    continue;
                }
                int parentId = Integer.parseInt(data[fieldIndex(i, 1)]);
                int role = Integer.parseInt(data[fieldIndex(i, 2)]);
                int flags = Integer.parseInt(data[fieldIndex(i, 9)]);
                AccessibilityNodeInfo info =
                        AccessibilityNodeInfo.obtain(host, virtualViewId);
                info.setSource(host, virtualViewId);
                if (parentId == 0) {
                    info.setParent(host);
                } else {
                    info.setParent(host, parentId);
                }
                info.setPackageName(host.getContext().getPackageName());
                info.setClassName(classNameForRole(role));
                info.setContentDescription(data[fieldIndex(i, 3)]);
                info.setVisibleToUser(host.isShown());
                String value = data[fieldIndex(i, 4)];
                if (role == 3 || role == 21) {
                    info.setText(value);
                    info.setEditable(role == 3);
                } else if (value != null && !value.isEmpty()) {
                    info.setText(value);
                }
                float density = host.getResources().getDisplayMetrics().density;
                int left = Math.round(Float.parseFloat(data[fieldIndex(i, 5)]) * density);
                int top = Math.round(Float.parseFloat(data[fieldIndex(i, 6)]) * density);
                int right = left + Math.round(
                        Float.parseFloat(data[fieldIndex(i, 7)]) * density);
                int bottom = top + Math.round(
                        Float.parseFloat(data[fieldIndex(i, 8)]) * density);
                info.setBoundsInParent(new Rect(left, top, right, bottom));
                info.setEnabled((flags & 1) == 0);
                info.setFocusable(isInteractiveRole(role));
                info.setClickable(isClickableRole(role));
                info.setSelected((flags & 8) != 0);
                if ((flags & 6) != 0 && isCheckableRole(role)) {
                    info.setCheckable(true);
                    info.setChecked((flags & 6) == 4);
                }
                if (isClickableRole(role)) {
                    info.addAction(AccessibilityNodeInfo.AccessibilityAction.ACTION_CLICK);
                }
                if (isInteractiveRole(role)) {
                    info.addAction(AccessibilityNodeInfo.AccessibilityAction.ACTION_FOCUS);
                }
                if (role == 3) {
                    info.addAction(AccessibilityNodeInfo.AccessibilityAction.ACTION_SET_TEXT);
                }
                if (accessibilityFocusedId == virtualViewId || (flags & 16) != 0) {
                    info.setAccessibilityFocused(true);
                    info.addAction(
                            AccessibilityNodeInfo.AccessibilityAction
                                    .ACTION_CLEAR_ACCESSIBILITY_FOCUS);
                } else {
                    info.addAction(
                            AccessibilityNodeInfo.AccessibilityAction
                                    .ACTION_ACCESSIBILITY_FOCUS);
                }
                for (int child = 0; child < nodeCount(data); child++) {
                    if (Long.parseLong(data[fieldIndex(child, 1)]) == virtualViewId) {
                        info.addChild(host, (int) nodeId(data, child));
                    }
                }
                return info;
            }
            return null;
        }

        @Override
        public List<AccessibilityNodeInfo> findAccessibilityNodeInfosByText(
                String text, int virtualViewId) {
            if (text == null || text.isEmpty()) {
                return new ArrayList<>();
            }
            String query = text.toLowerCase(java.util.Locale.ROOT);
            String[] data = snapshot();
            List<AccessibilityNodeInfo> matches = new ArrayList<>();
            for (int i = 0; i < nodeCount(data); i++) {
                int candidateId = Math.toIntExact(nodeId(data, i));
                if (!isInSubtree(data, candidateId, virtualViewId)) {
                    continue;
                }
                String name = data[fieldIndex(i, 3)];
                String value = data[fieldIndex(i, 4)];
                if ((name != null && name.toLowerCase(java.util.Locale.ROOT).contains(query))
                        || (value != null
                                && value.toLowerCase(java.util.Locale.ROOT).contains(query))) {
                    AccessibilityNodeInfo info = createAccessibilityNodeInfo(candidateId);
                    if (info != null) {
                        matches.add(info);
                    }
                }
            }
            return matches;
        }

        private boolean isInSubtree(String[] data, int nodeId, int rootId) {
            if (rootId == View.NO_ID) {
                return true;
            }
            int current = nodeId;
            for (int depth = 0; depth < nodeCount(data); depth++) {
                if (current == rootId) {
                    return true;
                }
                int parent = View.NO_ID;
                for (int i = 0; i < nodeCount(data); i++) {
                    if (nodeId(data, i) == current) {
                        parent = Integer.parseInt(data[fieldIndex(i, 1)]);
                        break;
                    }
                }
                if (parent == 0 || parent == View.NO_ID) {
                    return false;
                }
                current = parent;
            }
            return false;
        }

        @Override
        public boolean performAction(int virtualViewId, int action, Bundle arguments) {
            if (virtualViewId == View.NO_ID) {
                return false;
            }
            if (!containsNode(snapshot(), virtualViewId)) {
                return false;
            }
            if (action == AccessibilityNodeInfo.ACTION_ACCESSIBILITY_FOCUS) {
                if (!nativePerformAction(virtualViewId, 2, null)) {
                    return false;
                }
                accessibilityFocusedId = virtualViewId;
                sendVirtualEvent(
                        virtualViewId, AccessibilityEvent.TYPE_VIEW_ACCESSIBILITY_FOCUSED);
                return true;
            }
            if (action == AccessibilityNodeInfo.ACTION_CLEAR_ACCESSIBILITY_FOCUS) {
                if (accessibilityFocusedId == virtualViewId) {
                    accessibilityFocusedId = View.NO_ID;
                    sendVirtualEvent(
                            virtualViewId,
                            AccessibilityEvent.TYPE_VIEW_ACCESSIBILITY_FOCUS_CLEARED);
                }
                return true;
            }
            if (action == AccessibilityNodeInfo.ACTION_FOCUS) {
                if (!nativePerformAction(virtualViewId, 2, null)) {
                    return false;
                }
                sendVirtualEvent(virtualViewId, AccessibilityEvent.TYPE_VIEW_FOCUSED);
                return true;
            }
            if (action == AccessibilityNodeInfo.ACTION_CLICK) {
                if (!nativePerformAction(virtualViewId, 1, null)) {
                    return false;
                }
                sendVirtualEvent(virtualViewId, AccessibilityEvent.TYPE_VIEW_CLICKED);
                return true;
            }
            if (action == AccessibilityNodeInfo.ACTION_SET_TEXT && arguments != null) {
                CharSequence text =
                        arguments.getCharSequence(AccessibilityNodeInfo.ACTION_ARGUMENT_SET_TEXT_CHARSEQUENCE);
                if (text != null
                        && nativePerformAction(virtualViewId, 3, text.toString())) {
                    sendVirtualEvent(virtualViewId, AccessibilityEvent.TYPE_VIEW_TEXT_CHANGED);
                    return true;
                }
            }
            return false;
        }

        private void sendVirtualEvent(int virtualViewId, int eventType) {
            AccessibilityEvent event = AccessibilityEvent.obtain(eventType);
            event.setPackageName(host.getContext().getPackageName());
            event.setSource(host, virtualViewId);
            sendIfAccessibilityEnabled(host, event);
        }

        private static String classNameForRole(int role) {
            switch (role) {
                case 3: return "android.widget.EditText";
                case 4: return "android.widget.Button";
                case 5: return "android.widget.TextView";
                case 6: return "android.widget.CheckBox";
                case 7: return "android.widget.RadioButton";
                case 8: return "android.widget.Switch";
                case 9: return "android.widget.SeekBar";
                case 10: return "android.widget.Spinner";
                case 21: return "android.widget.EditText";
                default: return "android.view.View";
            }
        }

        private static boolean isInteractiveRole(int role) {
            return role == 3 || (role >= 4 && role <= 10) || role == 15 || role == 16 || role == 21;
        }

        private static boolean isClickableRole(int role) {
            return role == 4 || role == 5 || (role >= 6 && role <= 10) || role == 16;
        }

        private static boolean isCheckableRole(int role) {
            return role == 6 || role == 7 || role == 8;
        }
    }

    private static native String[] nativeNodeData();
    private static native boolean nativePerformAction(int nodeId, int action, String value);
}
