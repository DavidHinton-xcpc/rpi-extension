(function(start, log, emit, select, referenceOps, prefixesJSON) {
  "use strict";
  // Capture bridge dependencies before guest code can replace their globals or
  // prototypes. Native closures and request tokens stay inside this lexical scope.
  const emitRef = referenceOps.emit;
  const read = referenceOps.read, release = referenceOps.release, selectRef = referenceOps.select;
  const parse = JSON.parse, stringify = JSON.stringify, String_ = String;
  const Error_ = Error, Promise_ = Promise, isArray = Array.isArray;
  const isInteger = Number.isInteger;
  const freeze = Object.freeze, define = Object.defineProperty, setPrototypeOf = Object.setPrototypeOf;
  const keys = Object.keys, create = Object.create;
  const owns = Function.prototype.call.bind(Object.prototype.hasOwnProperty);
  const pending = new Map();
  const get = pending.get.bind(pending), set = pending.set.bind(pending);
  const remove = pending.delete.bind(pending);
  const finalized = new WeakMap();
  const mark = finalized.set.bind(finalized), nativeError = finalized.get.bind(finalized);
  const catalogJSON = referenceOps.catalog, describe = referenceOps.describe;
  const catalog = parse(catalogJSON());
  const prefixes = parse(prefixesJSON);
  const startsWith = Function.prototype.call.bind(String.prototype.startsWith);
  const tools = create(null);
  // Only plain parsed JSON is traversed, using captured intrinsics and indexed
  // work lists: guest-modified prototypes/iterators cannot intercept freezing.
  const deepFreeze = root => {
    const work = [root];
    for (let i = 0; i < work.length; i++) {
      const node = work[i];
      if (node === null || typeof node !== "object") continue;
      const names = keys(node);
      for (let j = 0; j < names.length; j++) {
        const child = node[names[j]];
        if (child !== null && typeof child === "object") {
          const descriptor = create(null);
          descriptor.value = child;
          descriptor.writable = descriptor.enumerable = descriptor.configurable = true;
          define(work, work.length, descriptor);
        }
      }
      freeze(node);
    }
    return root;
  };
  const receipt = token => {
    const value = create(null);
    let loaded;
    const fields = ["content", "details", "usage", "addedToolNames", "terminate", "structuredContent"];
    for (let i = 0; i < fields.length; i++) {
      const field = fields[i];
      const descriptor = create(null);
      // The receipt manifest has no presence bit. Keep legacy enumeration lazy
      // and expose optional output through an explicit read.
      descriptor.enumerable = field !== "structuredContent";
      descriptor.configurable = false;
      descriptor.get = freeze(() => {
        // Even cached reads must validate lifetime after explicit release.
        const text = read(token, loaded === undefined);
        if (loaded === undefined) loaded = deepFreeze(parse(text));
        return owns(loaded, field) ? loaded[field] : undefined;
      });
      define(value, field, descriptor);
    }
    return freeze(value);
  };
  const call = freeze((name, args) => new Promise_((resolve, reject) => {
    if (typeof name !== "string") throw new Error_("tool name must be a string");
    if (args === null || typeof args !== "object" || isArray(args))
      throw new Error_("tool arguments must be an object");
    const token = start(name, stringify(args));
    set(token, {resolve, reject});
  }));
  tools.call = call;
  // Never serialize the caller's directive: toJSON can change even an array's
  // meaning to null (all blocks). Snapshot once into a prototype-free array so
  // inherited setters/toJSON cannot intercept either construction or encoding.
  const normalizeIndices = indices => {
    if (indices === undefined || indices === null) return null;
    if (!isArray(indices)) throw new Error_("indices must be an array");
    const length = indices.length;
    if (!isInteger(length) || length < 0 || length > 128)
      throw new Error_("indices require at most 128 integers");
    const normalized = setPrototypeOf([], null);
    for (let i = 0; i < length; i++) {
      const index = indices[i];
      if (!isInteger(index) || index < 0) throw new Error_("invalid content index");
      const descriptor = create(null);
      descriptor.value = index;
      descriptor.writable = descriptor.enumerable = descriptor.configurable = true;
      define(normalized, i, descriptor);
    }
    return freeze(normalized);
  };
  tools.emit = freeze((value, indices) => {
    const provenance = nativeError(value);
    let encoded, normalized;
    try { normalized = normalizeIndices(indices); }
    catch (error) {
      if (provenance !== undefined && provenance.token)
        emitRef(provenance.token, "invalid emitted indices");
      else emit("invalid emitted indices");
      throw error;
    }
    if (provenance !== undefined && provenance.token) {
      // QuickJS stringify uses an internal array stack, which can encounter
      // guest prototype setters. Only stringify primitive numbers here.
      encoded = "null";
      if (normalized !== null) {
        encoded = "[";
        for (let i = 0; i < normalized.length; i++) {
          if (i) encoded += ",";
          encoded += stringify(normalized[i]);
        }
        encoded += "]";
      }
      return emitRef(provenance.token, encoded);
    }
    try {
      if (normalized !== null) {
        const source = isArray(value) ? value : value.content;
        if (!isArray(source))
          throw new Error_("indices require a content array");
        const selected = setPrototypeOf([], null);
        for (let i = 0; i < normalized.length; i++) {
          const index = normalized[i];
          if (index >= source.length)
            throw new Error_("invalid content index");
          const descriptor = create(null);
          descriptor.value = source[index];
          descriptor.writable = descriptor.enumerable = descriptor.configurable = true;
          define(selected, i, descriptor);
        }
        value = selected;
      }
      encoded = stringify(value);
    }
    catch (error) {
      // Latch the native fatal path using only a fixed string, never the value
      // that failed serialization. Catching this exception cannot restore success.
      emit("invalid emitted JSON");
      throw error;
    }
    // JSON.stringify(undefined/functions/symbols) returns undefined without
    // throwing; still enter native validation rather than failing conversion
    // before the sticky bridge latch.
    return emit(typeof encoded === "string" ? encoded : "invalid emitted JSON");
  });
  tools.result = freeze(value => {
    const provenance = nativeError(value);
    if (provenance === undefined)
      return select("invalid native result selection", false);
    if (provenance.token) return selectRef(provenance.token);
    let encoded;
    try {
      const selected = create(null);
      selected.content = value.content;
      selected.details = value.details;
      if (owns(value, "structuredContent")) selected.structuredContent = value.structuredContent;
      encoded = stringify(selected);
    }
    catch (error) {
      select("invalid native result selection", false);
      throw error;
    }
    return select(typeof encoded === "string" ? encoded : "invalid native result selection", provenance.isError);
  });
  tools.release = freeze(value => {
    const provenance = nativeError(value);
    if (provenance === undefined) throw new Error_("tools.release requires a native result");
    return release(provenance.token);
  });
  tools.list = freeze(() => parse(catalogJSON()));
  tools.describeNamespace = freeze(name => {
    if (typeof name !== "string") throw new Error_("namespace name must be a string");
    return parse(describe(name));
  });
  for (const tool of catalog) {
    if (!owns(tools, tool.name))
      tools[tool.name] = freeze(args => call(tool.name, args));
  }
  const expose = (name, value) => define(globalThis, name,
    {value: freeze(value), writable: false, configurable: false});
  // Pending prefixes are hints only. The native start guard checks the refreshed
  // effective catalog before any child is created, including computed keys.
  const discover = referenceOps.discover;
  for (const method of ["api", "searchTools", "describeTool", "describeNamespace"]) {
    expose(method, async (...args) => {
      const value = parse(discover(method, stringify(args)));
      return value === null ? undefined : value;
    });
  }
  freeze(tools);
  expose("tools", prefixes.length === 0 ? tools : new Proxy(tools, {
    get(target, key) {
      if (owns(target, key)) return target[key];
      if (typeof key === "string") {
        for (let i = 0; i < prefixes.length; i++) {
          if (startsWith(key, prefixes[i])) return freeze(args => call(key, args));
        }
      }
      return undefined;
    }
  }));
  const output = level => freeze((...args) => {
    let text = "";
    for (let i = 0; i < args.length; i++) {
      if (i) text += " ";
      const x = args[i];
      text += typeof x === "string" ? x : stringify(x) ?? String_(x);
    }
    log(level, text);
  });
  expose("print", output("print"));
  expose("console", {log:output("log"), info:output("info"),
    warn:output("warn"), error:output("error")});
  return (token, ok, payload, large) => {
    const entry = get(token);
    remove(token);
    const decoded = large ? undefined : parse(payload);
    const result = large ? receipt(token) : (ok ? decoded : decoded.result);
    mark(result, {isError:!ok, token:large ? token : 0});
    if (ok) entry.resolve(result);
    else {
      let message = "finalized tool error; inspect error.result";
      if (!large) message = decoded.message;
      const error = new Error_("tool returned isError: " + message);
      error.result = result;
      entry.reject(error);
    }
  };
})
