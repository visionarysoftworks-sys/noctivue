const textDecoder = new TextDecoder("utf-8", { fatal: true });
const textEncoder = new TextEncoder();
const semanticTags = new Set([
  "a", "button", "dialog", "div", "h1", "h2", "img", "input", "li", "progress",
  "p", "select", "span", "table", "textarea", "th", "ul",
]);
const ariaRoles = new Set([
  "alert", "checkbox", "columnheader", "combobox", "group", "img", "list",
  "listitem", "menuitem", "progressbar", "radio", "slider", "switch", "tab",
  "tablist", "textbox", "table",
]);
const inputTypes = new Set(["checkbox", "radio", "range", "text", "password"]);

function createBrowserHost(root, status, documentRef) {
  let instance;
  let heapPointer;

  function memory() {
    if (!instance) {
      throw new Error("WASM instance is not attached");
    }
    return instance.exports.memory;
  }

  function ensureMemory(end) {
    const wasmMemory = memory();
    const requiredPages = Math.ceil(end / 65536);
    if (requiredPages > wasmMemory.buffer.byteLength / 65536) {
      wasmMemory.grow(requiredPages - wasmMemory.buffer.byteLength / 65536);
    }
  }

  function allocate(size, alignment) {
    if (!Number.isInteger(size) || size < 0 || !Number.isInteger(alignment) || alignment < 1 ||
        (alignment & (alignment - 1)) !== 0) {
      throw new RangeError("Invalid WASM allocation request");
    }
    const aligned = Math.ceil(heapPointer / alignment) * alignment;
    const end = aligned + size;
    if (end > 0xffffffff) {
      throw new RangeError("WASM allocation exceeds the wasm32 address space");
    }
    ensureMemory(end);
    heapPointer = end;
    return aligned;
  }

  function readString(handle) {
    const wasmMemory = memory();
    if (!Number.isInteger(handle) || handle < 0 || handle + 8 > wasmMemory.buffer.byteLength) {
      throw new RangeError("Invalid Noctivue string descriptor");
    }
    const descriptor = new DataView(wasmMemory.buffer);
    const dataPointer = descriptor.getUint32(handle, true);
    const byteLength = descriptor.getUint32(handle + 4, true);
    if (dataPointer + byteLength > wasmMemory.buffer.byteLength) {
      throw new RangeError("Noctivue string descriptor points outside WASM memory");
    }
    return textDecoder.decode(new Uint8Array(wasmMemory.buffer, dataPointer, byteLength));
  }

  function writeString(value) {
    const bytes = textEncoder.encode(value);
    const dataPointer = allocate(bytes.byteLength, 1);
    new Uint8Array(memory().buffer, dataPointer, bytes.byteLength).set(bytes);
    const descriptorPointer = allocate(8, 4);
    const descriptor = new DataView(memory().buffer);
    descriptor.setUint32(descriptorPointer, dataPointer, true);
    descriptor.setUint32(descriptorPointer + 4, bytes.byteLength, true);
    return descriptorPointer;
  }

  function dispatchNoctivueEvent(kind, first, second, third) {
    const result = instance.exports.browser_event(
      BigInt(kind),
      BigInt(first),
      BigInt(second),
      BigInt(third),
    );
    if (result !== 0) {
      throw new Error(`Noctivue GUI event dispatch failed with status ${result}`);
    }
  }

  function createDashboard(titleHandle, subtitleHandle) {
    const header = documentRef.createElement("header");
    const heading = documentRef.createElement("h1");
    const subtitle = documentRef.createElement("p");
    const metrics = documentRef.createElement("section");
    const actions = documentRef.createElement("div");
    heading.id = "dashboard-title";
    heading.textContent = readString(titleHandle);
    subtitle.textContent = readString(subtitleHandle);
    metrics.className = "metrics";
    metrics.setAttribute("aria-label", "Key metrics");
    actions.className = "dashboard-actions";
    header.append(heading, subtitle);
    root.replaceChildren(header, metrics, actions);
    root.setAttribute("aria-labelledby", heading.id);
    return 0;
  }

  function createMetric(id, labelHandle, valueHandle, detailHandle) {
    if (!Number.isInteger(id) || id < 1) {
      return -1;
    }
    const card = documentRef.createElement("article");
    const label = documentRef.createElement("h2");
    const value = documentRef.createElement("strong");
    const detail = documentRef.createElement("p");
    card.className = "metric-card";
    card.dataset.metricId = String(id);
    label.textContent = readString(labelHandle);
    value.className = "metric-value";
    value.textContent = readString(valueHandle);
    detail.textContent = readString(detailHandle);
    card.append(label, value, detail);
    root.querySelector(".metrics").append(card);
    return 0;
  }

  function getSemanticWidgetChecked(id, defaultChecked) {
    if (!Number.isInteger(id) || id < 1 ||
        !Number.isInteger(defaultChecked) || (defaultChecked !== 0 && defaultChecked !== 1)) {
      return -1;
    }
    const stored = documentRef.defaultView.localStorage.getItem(`noctivue.control.${id}.checked`);
    if (stored === null) return defaultChecked;
    if (stored === "true") return 1;
    if (stored === "false") return 0;
    throw new Error(`Invalid persisted checkbox state for control ${id}`);
  }

  function setSemanticWidgetChecked(id, checked) {
    if (!Number.isInteger(id) || id < 1 ||
        !Number.isInteger(checked) || (checked !== 0 && checked !== 1)) {
      return -1;
    }
    const element = documentRef.getElementById(`noctivue-control-${id}`);
    if (!element || (element.type !== "checkbox" && element.type !== "radio")) {
      return -1;
    }
    documentRef.defaultView.localStorage.setItem(
      `noctivue.control.${id}.checked`,
      checked === 1 ? "true" : "false",
    );
    element.checked = checked === 1;
    return 0;
  }

  function createSemanticWidget(
    id,
    tagHandle,
    roleHandle,
    nameHandle,
    labelHandle,
    inputTypeHandle,
    checked,
  ) {
    if (!Number.isInteger(id) || id < 0 || !Number.isInteger(checked) ||
        (checked !== 0 && checked !== 1)) {
      return -1;
    }
    const tag = readString(tagHandle);
    const role = readString(roleHandle);
    const name = readString(nameHandle);
    const label = readString(labelHandle);
    const inputType = readString(inputTypeHandle);
    if (!semanticTags.has(tag) || (role !== "" && !ariaRoles.has(role)) ||
        (inputType !== "" && !inputTypes.has(inputType)) ||
        (tag === "input" && (inputType === "" || name === "")) ||
        (tag === "img" && name === "")) {
      return -1;
    }
    const element = documentRef.createElement(tag);
    element.id = `noctivue-control-${id}`;
    if (role !== "") element.setAttribute("role", role);
    if (name !== "") element.setAttribute("aria-label", name);
    if (tag === "input") element.type = inputType;
    if (tag === "button") element.type = "button";
    if (tag === "input" && (inputType === "checkbox" || inputType === "radio")) {
      element.checked = checked === 1;
    }
    if (tag !== "input" && tag !== "img") element.textContent = label;
    if (tag === "button") {
      element.addEventListener("click", () => dispatchNoctivueEvent(5, id, 0, 0));
    }
    let renderedElement = element;
    if (tag === "input" && label !== "") {
      const labelElement = documentRef.createElement("label");
      labelElement.className = "dashboard-control";
      labelElement.append(element, documentRef.createTextNode(label));
      renderedElement = labelElement;
    }
    if (tag === "input" && (inputType === "checkbox" || inputType === "radio")) {
      element.addEventListener("change", () =>
        dispatchNoctivueEvent(28, id, element.checked ? 1 : 0, 0));
    }
    root.querySelector(".dashboard-actions").append(renderedElement);
    return 0;
  }

  const imports = {
    "noctivue.host": {
      noctivue_dom_create_dashboard: createDashboard,
      noctivue_dom_create_metric: createMetric,
      noctivue_dom_create_semantic_widget: createSemanticWidget,
      noctivue_dom_get_semantic_widget_checked: getSemanticWidgetChecked,
      noctivue_dom_set_semantic_widget_checked: setSemanticWidgetChecked,
      noctivue_dom_set_status: (handle) => {
        status.textContent = readString(handle);
        return 0;
      },
    },
    "noctivue:memory": {
      alloc: allocate,
    },
    "noctivue:string": {
      concat_utf8: (left, right) => writeString(readString(left) + readString(right)),
      from_i64: (value, signed) =>
        writeString(signed ? BigInt.asIntN(64, value).toString() : BigInt.asUintN(64, value).toString()),
    },
  };

  return {
    imports,
    attach(wasmInstance) {
      instance = wasmInstance;
      heapPointer = Number(instance.exports.__heap_base.value);
    },
  };
}

export async function mountNoctivue(root, status, wasmBytes, documentRef = document) {
  if (!root || !status || !wasmBytes) {
    throw new TypeError("A root element, status element, and WASM module are required");
  }
  const host = createBrowserHost(root, status, documentRef);
  const { instance } = await WebAssembly.instantiate(wasmBytes, host.imports);
  host.attach(instance);
  instance.exports.main();
  return instance;
}
