const textDecoder = new TextDecoder("utf-8", { fatal: true });
const textEncoder = new TextEncoder();

function createBrowserHost(documentRef) {
  let instance;
  let heapPointer;
  let eventCount = 0;
  let animationFrame = 0;
  let lastFrameTime = 0;
  let smoothedFps = 60;
  const nodes = Array.from({ length: 12 }, (_, index) => ({
    x: 40 + (index * 33) % 220,
    y: 30 + (index * 27) % 105,
    vx: (index % 2 === 0 ? 1 : -1) * (1.2 + (index % 4) * 0.35),
    vy: (index % 3 === 0 ? -1 : 1) * (0.9 + (index % 3) * 0.4),
    radius: 4 + (index % 3) * 2,
  }));

  function wasmMemory() {
    if (!instance) throw new Error("Noctivue WASM instance is not attached");
    return instance.exports.memory;
  }

  function ensureMemory(end) {
    const memory = wasmMemory();
    const requiredPages = Math.ceil(end / 65536);
    const currentPages = memory.buffer.byteLength / 65536;
    if (requiredPages > currentPages) memory.grow(requiredPages - currentPages);
  }

  function allocate(size, alignment) {
    if (!Number.isInteger(size) || size < 0 || !Number.isInteger(alignment) ||
        alignment < 1 || (alignment & (alignment - 1)) !== 0) {
      throw new RangeError("Invalid WASM allocation request");
    }
    const aligned = Math.ceil(heapPointer / alignment) * alignment;
    const end = aligned + size;
    if (end > 0xffffffff) throw new RangeError("WASM allocation exceeds wasm32 address space");
    ensureMemory(end);
    heapPointer = end;
    return aligned;
  }

  function readString(handle) {
    const memory = wasmMemory();
    if (!Number.isInteger(handle) || handle < 0 || handle + 8 > memory.buffer.byteLength) {
      throw new RangeError("Invalid Noctivue string descriptor");
    }
    const view = new DataView(memory.buffer);
    const pointer = view.getUint32(handle, true);
    const length = view.getUint32(handle + 4, true);
    if (pointer + length > memory.buffer.byteLength) {
      throw new RangeError("Noctivue string descriptor is outside WASM memory");
    }
    return textDecoder.decode(new Uint8Array(memory.buffer, pointer, length));
  }

  function writeString(value) {
    const bytes = textEncoder.encode(value);
    const pointer = allocate(bytes.byteLength, 1);
    new Uint8Array(wasmMemory().buffer, pointer, bytes.byteLength).set(bytes);
    const descriptor = allocate(8, 4);
    const view = new DataView(wasmMemory().buffer);
    view.setUint32(descriptor, pointer, true);
    view.setUint32(descriptor + 4, bytes.byteLength, true);
    return descriptor;
  }

  function resolveElement(id) {
    if (id === "html") return documentRef.documentElement;
    if (id === "body") return documentRef.body;
    if (id === "child0" || id === "child1" || id === "child2") {
      return documentRef.querySelectorAll(".chk-child")[Number(id.slice(-1))];
    }
    if (id.startsWith("chip:")) {
      return documentRef.querySelector(`[data-chip="${CSS.escape(id.slice(5))}"]`);
    }
    if (id.startsWith("segment:")) {
      return documentRef.querySelector(`[data-seg="${CSS.escape(id.slice(8))}"]`);
    }
    if (id.startsWith("tab:")) {
      return documentRef.querySelector(`[data-tab="${CSS.escape(id.slice(4))}"]`);
    }
    if (id.startsWith("layoutNode")) {
      const index = Number(id.slice("layoutNode".length));
      return documentRef.querySelector(`.layout-node[data-index="${index}"]`);
    }
    if (id.startsWith("typeSample")) {
      return documentRef.querySelector(`.type-sample[data-sp="${id.slice("typeSample".length)}"]`);
    }
    const element = documentRef.getElementById(id);
    if (!element) throw new Error(`Unknown Noctivue UI element: ${id}`);
    return element;
  }

  function readValue(id) {
    if (id === "windowWidth") return Math.round(window.innerWidth);
    if (id === "windowHeight") return Math.round(window.innerHeight);
    if (id === "layoutNodeCount") {
      return Number(documentRef.getElementById("flexStage").dataset.nodeCount || 0);
    }
    if (id === "accBodyHeight") return Math.ceil(resolveElement("accBody").scrollHeight);
    if (id === "stepVal") return Number.parseInt(resolveElement(id).textContent, 10) || 0;
    if (id === "inputText" || id === "typeInput") return resolveElement(id).value.length;
    if (id === "densitySel" || id === "fontScaleSlider" || id === "xformScale") {
      return Math.round(Number(resolveElement(id).value) * 100);
    }
    if (id === "layoutMode" || id === "layoutJustify" || id === "layoutAlign") {
      return resolveElement(id).selectedIndex;
    }
    if (id === "scrollBox") {
      const element = resolveElement(id);
      const maximum = element.scrollHeight - element.clientHeight;
      return maximum > 0 ? Math.round((element.scrollTop / maximum) * 100) : 0;
    }
    const element = resolveElement(id);
    return Number.parseInt(element.value, 10) || 0;
  }

  function setText(id, value) {
    resolveElement(id).textContent = value;
    return 0;
  }

  function setValue(id, value) {
    const element = resolveElement(id);
    if (id === "densitySel" || id === "fontScaleSlider" || id === "xformScale") {
      element.value = String(value / 100);
    } else if (id === "layoutMode") {
      element.value = ["row", "col", "wrap", "grid", "box"][value] || "row";
    } else if (id === "layoutJustify") {
      element.value = ["flex-start", "center", "flex-end", "space-between", "space-evenly"][value] || "flex-start";
    } else if (id === "layoutAlign") {
      element.value = ["stretch", "flex-start", "center", "flex-end"][value] || "stretch";
    } else {
      element.value = String(value);
    }
    return 0;
  }

  function readFlag(id, name) {
    const element = resolveElement(id);
    if (name.startsWith("class:")) return element.classList.contains(name.slice(6)) ? 1 : 0;
    if (name === "checked") return element.checked ? 1 : 0;
    if (name === "indeterminate") return element.indeterminate ? 1 : 0;
    if (name === "theme-dark") return element.dataset.theme === "dark" ? 1 : 0;
    if (name === "data-running" || name === "data-dragging") {
      return element.getAttribute(name) === "true" ? 1 : 0;
    }
    return element.getAttribute(name) === "true" ? 1 : 0;
  }

  function setFlag(id, name, enabled) {
    const element = resolveElement(id);
    const value = enabled === 1;
    if (name.startsWith("class:")) {
      element.classList.toggle(name.slice(6), value);
    } else if (name === "checked" || name === "indeterminate") {
      element[name] = value;
    } else {
      element.setAttribute(name, String(value));
    }
    return 0;
  }

  function setAttribute(id, name, value) {
    resolveElement(id).setAttribute(name, value);
    return 0;
  }

  function setStyle(id, name, value) {
    const element = resolveElement(id);
    if (name.startsWith("--")) element.style.setProperty(name, value);
    else element.style[name] = value;
    return 0;
  }

  function dispatch(kind, first, second = 0, third = 0) {
    const result = instance.exports.browser_event(
      BigInt(kind),
      BigInt(first),
      BigInt(second),
      BigInt(third),
    );
    if (result !== 0) throw new Error(`Noctivue rejected browser event ${kind}/${first}: ${result}`);
  }

  function appendLog(kind, message) {
    eventCount += 1;
    setText("statEvents", String(eventCount));
    if (documentRef.getElementById("btnLogPause").classList.contains("btn-active")) return 0;
    const row = documentRef.createElement("div");
    row.className = "log-entry";
    const time = documentRef.createElement("span");
    time.className = "log-time";
    time.textContent = new Date().toTimeString().slice(0, 8);
    const category = documentRef.createElement("span");
    category.className = `log-kind kind-${kind}`;
    category.textContent = kind;
    const details = documentRef.createElement("span");
    details.className = "log-msg";
    details.textContent = message;
    row.append(time, category, details);
    const log = documentRef.getElementById("eventLog");
    log.prepend(row);
    while (log.children.length > 60) log.lastElementChild.remove();
    return 0;
  }

  function showSnackbar(message, action) {
    const stack = documentRef.getElementById("toastStack");
    stack.replaceChildren();
    const toast = documentRef.createElement("div");
    toast.className = "toast";
    const text = documentRef.createElement("span");
    text.textContent = message;
    toast.append(text);
    if (action !== "") {
      const button = documentRef.createElement("button");
      button.className = "toast-action";
      button.type = "button";
      button.textContent = action;
      button.addEventListener("click", () => toast.remove());
      toast.append(button);
    }
    stack.append(toast);
    window.setTimeout(() => toast.remove(), 3400);
    return 0;
  }

  function bindClick(id, eventId) {
    const element = resolveElement(id);
    element.addEventListener("click", () => dispatch(5, eventId));
  }

  function bindValue(id, eventId, eventName = "input") {
    const element = resolveElement(id);
    element.addEventListener(eventName, () => {
      if (id === "typeInput") syncTypePreview();
      dispatch(6, eventId, readValue(id));
    });
  }

  function bindControls() {
    const clickTargets = [
      ["btnPhone", 1], ["btnBoxes", 2], ["btnGrid", 3], ["btnTheme", 4], ["btnReset", 5],
      ["btnAddNode", 25], ["btnRemoveNode", 26],
      ["btnDemoPrimary", 30], ["btnDemoTonal", 31], ["btnDemoOutline", 32],
      ["btnDemoGhost", 33], ["btnDemoDanger", 34], ["btnDemoLoading", 35],
      ["btnFabIcon", 36], ["btnFabExt", 37], ["stepDec", 41], ["stepInc", 42],
      ["swVsync", 50], ["btnOpenModal", 59], ["btnOpenSheet", 60], ["btnSnackbar", 61],
      ["btnCloseModal", 62], ["btnConfirmModal", 63], ["btnCloseSheet", 64],
      ["sheetOpt1", 65], ["sheetOpt2", 66], ["btnSimBack", 67], ["btnLogPause", 68],
      ["btnLogClear", 69], ["btnAnimToggle", 73], ["btnRace", 75], ["btnResetXform", 76],
    ];
    for (const [id, eventId] of clickTargets) bindClick(id, eventId);

    bindValue("densitySel", 10, "change");
    bindValue("fontScaleSlider", 11);
    bindValue("layoutMode", 20, "change");
    bindValue("layoutJustify", 21, "change");
    bindValue("layoutAlign", 22, "change");
    bindValue("layoutGap", 23);
    bindValue("layoutPad", 24);
    bindValue("inputText", 40);
    bindValue("progSlider", 54);
    bindValue("typeInput", 70);
    bindValue("radiusSlider", 71);
    bindValue("animSpeed", 74);
    bindValue("xformRot", 77);
    bindValue("xformScale", 78);
    bindValue("xformSkew", 79);

    const checkboxIds = new Map([["chkAll", 46]]);
    documentRef.querySelectorAll(".chk-child").forEach((element, index) => {
      checkboxIds.set(element, 47 + index);
    });
    documentRef.getElementById("chkAll").addEventListener("change", (event) =>
      dispatch(28, 46, event.currentTarget.checked ? 1 : 0));
    for (const [element, eventId] of checkboxIds) {
      if (typeof element === "string") continue;
      element.addEventListener("change", () =>
        dispatch(28, eventId, element.checked ? 1 : 0));
    }

    documentRef.querySelectorAll("#chipGroup .chip").forEach((element, index) =>
      element.addEventListener("click", () => dispatch(5, 43 + index)));
    documentRef.querySelectorAll(".seg-btn").forEach((element, index) =>
      element.addEventListener("click", () => dispatch(5, 51 + index)));
    documentRef.querySelectorAll(".tab-btn").forEach((element, index) =>
      element.addEventListener("click", () => dispatch(5, 55 + index)));

    documentRef.getElementById("accTrigger").addEventListener("click", () => dispatch(5, 58));
    documentRef.getElementById("scrollBox").addEventListener("scroll", () =>
      dispatch(6, 72, readValue("scrollBox")));
    documentRef.getElementById("flexStage").addEventListener("click", (event) => {
      const node = event.target.closest(".layout-node");
      if (node) dispatch(5, 1200 + Number(node.dataset.index));
    });

    const pad = documentRef.getElementById("pointerPad");
    const coordinates = (event) => {
      const rect = pad.getBoundingClientRect();
      return [
        Math.max(0, Math.min(Math.round(rect.width), Math.round(event.clientX - rect.left))),
        Math.max(0, Math.min(Math.round(rect.height), Math.round(event.clientY - rect.top))),
      ];
    };
    pad.addEventListener("pointerdown", (event) => {
      const [x, y] = coordinates(event);
      pad.setAttribute("data-dragging", "true");
      pad.setPointerCapture(event.pointerId);
      dispatch(21, x, y, 1);
    });
    pad.addEventListener("pointermove", (event) => {
      const [x, y] = coordinates(event);
      dispatch(20, x, y);
    });
    pad.addEventListener("pointerup", (event) => {
      const [x, y] = coordinates(event);
      dispatch(22, x, y, 1);
    });
    pad.addEventListener("pointercancel", () => dispatch(23, 0, 0));

    window.addEventListener("keydown", (event) => {
      if (event.key === "Escape") dispatch(5, 67);
    });
    window.addEventListener("resize", () => dispatch(3, window.innerWidth, window.innerHeight));
    return 0;
  }

  function renderLayoutNodes(count) {
    const stage = documentRef.getElementById("flexStage");
    const children = [];
    for (let index = 1; index <= count; index += 1) {
      const node = documentRef.createElement("div");
      node.className = "layout-node";
      node.dataset.index = String(index);
      const label = documentRef.createElement("span");
      label.className = "node-idx";
      label.textContent = `Item ${index}`;
      const size = documentRef.createElement("span");
      size.className = "node-dim";
      size.textContent = "-- × -- dp";
      node.append(label, size);
      children.push(node);
    }
    stage.replaceChildren(...children);
    stage.dataset.nodeCount = String(count);
    return 0;
  }

  function createScrollRow(index) {
    const row = documentRef.createElement("div");
    row.className = "scrollbox-row";
    const label = documentRef.createElement("span");
    label.className = "truncate";
    label.textContent = `item(${index}) — LazyColumn row with overflow ellipsis clipping test`;
    const number = documentRef.createElement("span");
    number.className = "ctrl-val";
    number.textContent = `#${index}`;
    row.append(label, number);
    documentRef.getElementById("scrollRows").append(row);
    return 0;
  }

  function measureLayout() {
    const stage = documentRef.getElementById("flexStage");
    const rect = stage.getBoundingClientRect();
    documentRef.getElementById("stageDimBadge").textContent =
      `${Math.round(rect.width)} × ${Math.round(rect.height)} dp`;
    stage.querySelectorAll(".layout-node").forEach((node) => {
      const size = node.querySelector(".node-dim");
      const bounds = node.getBoundingClientRect();
      size.textContent = `${Math.round(bounds.width)} × ${Math.round(bounds.height)} dp`;
    });
    return 0;
  }

  function renderSwatches() {
    const tokens = [
      ["primary", "--accent"], ["primaryCont", "--accent-soft"], ["surface", "--surface"],
      ["surfCont", "--surface-subtle"], ["outline", "--border-strong"], ["error", "--danger"],
    ];
    const styles = getComputedStyle(documentRef.documentElement);
    const grid = documentRef.getElementById("swatchGrid");
    grid.replaceChildren();
    for (const [name, property] of tokens) {
      const swatch = documentRef.createElement("div");
      swatch.className = "swatch";
      const color = documentRef.createElement("div");
      color.className = "swatch-color";
      color.style.background = `var(${property})`;
      const meta = documentRef.createElement("div");
      meta.className = "swatch-meta";
      const label = documentRef.createElement("span");
      label.className = "swatch-name";
      label.textContent = name;
      const value = documentRef.createElement("span");
      value.className = "swatch-hex";
      value.textContent = styles.getPropertyValue(property).trim();
      meta.append(label, value);
      swatch.append(color, meta);
      grid.append(swatch);
    }
    return 0;
  }

  function drawPointer(x, y) {
    documentRef.getElementById("padCrossX").style.top = `${y}px`;
    documentRef.getElementById("padCrossY").style.left = `${x}px`;
    const dot = documentRef.getElementById("padDot");
    dot.style.left = `${x}px`;
    dot.style.top = `${y}px`;
    return 0;
  }

  function syncTypePreview() {
    const value = documentRef.getElementById("typeInput").value || " ";
    documentRef.querySelectorAll("#typeRamp .type-sample").forEach((element) => {
      element.textContent = value;
    });
    return 0;
  }

  function clearLog() {
    documentRef.getElementById("eventLog").replaceChildren();
    eventCount = 0;
    setText("statEvents", "0");
    return 0;
  }

  function animateTracks(forward) {
    documentRef.querySelectorAll(".track-puck").forEach((puck) => {
      const maximum = puck.parentElement.clientWidth - 26;
      puck.style.transition = `transform 1s ${puck.dataset.ease}`;
      puck.style.transform = `translateX(${forward ? maximum : 0}px)`;
    });
    return 0;
  }

  function resizeCanvas() {
    const canvas = documentRef.getElementById("motionCanvas");
    const rect = canvas.parentElement.getBoundingClientRect();
    const ratio = window.devicePixelRatio || 1;
    canvas.width = Math.max(1, Math.floor(rect.width * ratio));
    canvas.height = Math.max(1, Math.floor(rect.height * ratio));
    const context = canvas.getContext("2d");
    context.setTransform(ratio, 0, 0, ratio, 0, 0);
  }

  function drawFrame(timestamp) {
    const canvas = documentRef.getElementById("motionCanvas");
    const context = canvas.getContext("2d");
    const width = canvas.clientWidth;
    const height = canvas.clientHeight;
    const delta = Math.min(50, Math.max(1, timestamp - (lastFrameTime || timestamp)));
    lastFrameTime = timestamp;
    smoothedFps = smoothedFps * 0.9 + (1000 / delta) * 0.1;
    context.clearRect(0, 0, width, height);
    context.strokeStyle = "rgba(208, 188, 255, 0.1)";
    for (let x = 24; x < width; x += 24) {
      context.beginPath();
      context.moveTo(x, 0);
      context.lineTo(x, height);
      context.stroke();
    }
    for (let y = 24; y < height; y += 24) {
      context.beginPath();
      context.moveTo(0, y);
      context.lineTo(width, y);
      context.stroke();
    }
    const running = documentRef.getElementById("btnAnimToggle").getAttribute("data-running") !== "false";
    const speed = Number(documentRef.getElementById("animSpeed").value);
    const multiplier = running ? speed * (delta / 16.67) : 0;
    for (const node of nodes) {
      node.x += node.vx * multiplier;
      node.y += node.vy * multiplier;
      if (node.x < node.radius || node.x > width - node.radius) node.vx *= -1;
      if (node.y < node.radius || node.y > height - node.radius) node.vy *= -1;
      node.x = Math.max(node.radius, Math.min(width - node.radius, node.x));
      node.y = Math.max(node.radius, Math.min(height - node.radius, node.y));
    }
    for (let left = 0; left < nodes.length; left += 1) {
      for (let right = left + 1; right < nodes.length; right += 1) {
        const distance = Math.hypot(nodes[left].x - nodes[right].x, nodes[left].y - nodes[right].y);
        if (distance < 85) {
          context.strokeStyle = `rgba(208, 188, 255, ${(1 - distance / 85) * 0.45})`;
          context.beginPath();
          context.moveTo(nodes[left].x, nodes[left].y);
          context.lineTo(nodes[right].x, nodes[right].y);
          context.stroke();
        }
      }
    }
    nodes.forEach((node, index) => {
      context.fillStyle = index % 2 === 0 ? "#d0bcff" : "#6750a4";
      context.beginPath();
      context.arc(node.x, node.y, node.radius, 0, Math.PI * 2);
      context.fill();
    });
    if (animationFrame % 12 === 0) {
      const fps = Math.round(smoothedFps);
      documentRef.getElementById("canvasHud").textContent =
        running ? `${fps} fps · ${delta.toFixed(1)} ms` : "paused";
      documentRef.getElementById("statFps").textContent = running ? `${fps} fps` : "paused";
    }
    animationFrame += 1;
    requestAnimationFrame(drawFrame);
  }

  const imports = {
    "noctivue.host": {
      noctivue_dom_bind_controls: bindControls,
      noctivue_dom_get_value: (id) => readValue(readString(id)),
      noctivue_dom_get_flag: (id, name) => readFlag(readString(id), readString(name)),
      noctivue_dom_set_text: (id, value) => setText(readString(id), readString(value)),
      noctivue_dom_set_value: (id, value) => setValue(readString(id), value),
      noctivue_dom_set_flag: (id, name, enabled) => setFlag(readString(id), readString(name), enabled),
      noctivue_dom_set_attribute: (id, name, value) =>
        setAttribute(readString(id), readString(name), readString(value)),
      noctivue_dom_set_style: (id, name, value) =>
        setStyle(readString(id), readString(name), readString(value)),
      noctivue_dom_set_body_class: (name, enabled) =>
        (documentRef.body.classList.toggle(readString(name), enabled === 1), 0),
      noctivue_dom_render_layout_nodes: renderLayoutNodes,
      noctivue_dom_create_scroll_row: createScrollRow,
      noctivue_dom_measure_layout: measureLayout,
      noctivue_dom_render_swatches: renderSwatches,
      noctivue_dom_log_event: (kind, message) => appendLog(readString(kind), readString(message)),
      noctivue_dom_clear_log: clearLog,
      noctivue_dom_show_snackbar: (message, action) => showSnackbar(readString(message), readString(action)),
      noctivue_dom_animate_tracks: (forward) => animateTracks(forward === 1),
      noctivue_dom_draw_pointer: drawPointer,
      noctivue_dom_sync_type_preview: syncTypePreview,
    },
    "noctivue:memory": { alloc: allocate },
    "noctivue:string": {
      concat_utf8: (left, right) => writeString(readString(left) + readString(right)),
      from_i64: (value, signed) =>
        writeString(signed ? BigInt.asIntN(64, value).toString() : BigInt.asUintN(64, value).toString()),
      from_bool: (value) => writeString(value === 1 ? "true" : "false"),
    },
  };

  return {
    imports,
    attach(wasmInstance) {
      instance = wasmInstance;
      heapPointer = Number(instance.exports.__heap_base.value);
      resizeCanvas();
      requestAnimationFrame(drawFrame);
    },
  };
}

export async function mountNoctivue(wasmBytes, documentRef = document) {
  if (!wasmBytes || !documentRef?.body) {
    throw new TypeError("A WASM module and parsed reference document are required");
  }
  const host = createBrowserHost(documentRef);
  const { instance } = await WebAssembly.instantiate(wasmBytes, host.imports);
  host.attach(instance);
  instance.exports.main();
  return instance;
}
