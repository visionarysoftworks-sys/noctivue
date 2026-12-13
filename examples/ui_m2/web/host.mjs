const textDecoder = new TextDecoder("utf-8", { fatal: true });
const textEncoder = new TextEncoder();

function createBrowserHost(root, status, documentRef) {
  let instance;
  let heapPointer;
  let refreshCount = 0;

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

  function createButton(id, labelHandle) {
    if (!Number.isInteger(id) || id < 0) {
      return -1;
    }
    const button = documentRef.createElement("button");
    button.id = `noctivue-control-${id}`;
    button.type = "button";
    button.textContent = readString(labelHandle);
    button.addEventListener("click", () => {
      refreshCount += 1;
      const result = instance.exports.browser_refresh(refreshCount);
      if (result !== 0) {
        throw new Error(`Noctivue refresh callback failed with status ${result}`);
      }
    });
    root.querySelector(".dashboard-actions").append(button);
    return 0;
  }

  const imports = {
    "noctivue.host": {
      noctivue_dom_create_dashboard: createDashboard,
      noctivue_dom_create_metric: createMetric,
      noctivue_dom_create_button: createButton,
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
