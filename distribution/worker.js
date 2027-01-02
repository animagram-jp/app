self.addEventListener("message", async (event) => {
    const { type, payload } = event.data;
    if (type !== "start") return;

    const { default: instantiate, arena_offset, initialize, serve } = await import(payload.app_url);
    const wasm = await instantiate({ module_or_path: payload.module, memory: payload.memory });

    initialize();
    self.postMessage({ type: "ready", arena_offset: arena_offset() });

    await serve(...payload.environment);

    if (wasm.__stack_alloc.value !== 0) wasm.__wbindgen_thread_destroy();
    self.postMessage({ type: "done" });
    self.close();
});
