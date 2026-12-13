const textDecoder = new TextDecoder("utf-8", { fatal: true });
const textEncoder = new TextEncoder();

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

  function position(element, x, y, width, height) {
    const [left, top, elementWidth, elementHeight] = [x, y, width, height].map(Number);
    if (![left, top, elementWidth, elementHeight].every(Number.isSafeInteger) ||
        elementWidth < 0 || elementHeight < 0) {
      return false;
    }
    element.style.left = `${left}px`;
    element.style.top = `${top}px`;
    element.style.width = `${elementWidth}px`;
    element.style.height = `${elementHeight}px`;
    return true;
  }

  function createTextField(id, x, y, width, height, labelText, placeholder) {
    if (!Number.isInteger(id) || id < 0) {
      return -1;
    }
    const label = documentRef.createElement("label");
    const input = documentRef.createElement("input");
    const controlId = `noctivue-control-${id}`;
    label.className = "nv-label";
    label.htmlFor = controlId;
    label.textContent = readString(labelText);
    input.id = controlId;
    input.className = "nv-control";
    input.type = "text";
    input.placeholder = readString(placeholder);
    input.setAttribute("aria-label", label.textContent);
    const top = Number(y);
    if (!Number.isSafeInteger(top) ||
        !position(label, x, top - 25, width, 20) ||
        !position(input, x, top, width, height)) {
      return -1;
    }
    root.append(label, input);
    return 0;
  }

  function createButton(id, x, y, width, height, labelText) {
    if (!Number.isInteger(id) || id < 0) {
      return -1;
    }
    const button = documentRef.createElement("button");
    button.id = `noctivue-control-${id}`;
    button.className = "nv-control";
    button.type = "button";
    button.textContent = readString(labelText);
    if (!position(button, x, y, width, height)) {
      return -1;
    }
    button.addEventListener("click", () => {
      const value = root.querySelector("input")?.value ?? "";
      const result = instance.exports.browser_save(writeString(value));
      if (result !== 0) {
        throw new Error(`Noctivue Save callback failed with status ${result}`);
      }
    });
    root.append(button);
    return 0;
  }

  const imports = {
    "noctivue.host": {
      noctivue_dom_create_button: createButton,
      noctivue_dom_create_text_field: createTextField,
      noctivue_dom_set_status: (handle) => {
        status.textContent = readString(handle);
        return 0;
      },
      noctivue_dom_set_status_handle: (handle) => {
        status.textContent = readString(handle);
        return 0;
      },
    },
    "noctivue:memory": {
      alloc: allocate,
    },
    "noctivue:string": {
      concat_utf8: (left, right) => writeString(readString(left) + readString(right)),
      from_i64: (value, signed) => writeString(signed ? BigInt.asIntN(64, value).toString() : BigInt.asUintN(64, value).toString()),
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
