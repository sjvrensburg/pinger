// The sector worker (Q329, docs/web.md): a second copy of the program that only generates sectors.
globalThis.pingerWorker = true;

let ready;
onmessage = async ({ data }) => {
  if (data.module) {
    ready = import(data.program).then(async game => {
      await game.default({ module_or_path: data.module });
      return game;
    });
    ready.catch(() => {}); // told to the page with the request that needs it
    return;
  }
  try {
    const bytes = (await ready).pinger_find_sector(data.request);
    postMessage({ id: data.id, bytes }, [bytes.buffer]);
  } catch (error) {
    postMessage({ id: data.id, error: String(error?.message ?? error) });
  }
};
