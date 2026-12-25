// Looks into the memory of a page. Both ways clean up the memory first, so they find only what something still holds.

import { until } from "./covers.mjs";

/** The number of files (`Blob`) that the page holds. */
export async function filesIn(page) {
  const objectGroup = "files";
  const { result } = await page.send("Runtime.evaluate", { expression: "Blob.prototype", objectGroup });
  const { objects } = await page.send("Runtime.queryObjects", { prototypeObjectId: result.objectId, objectGroup });
  const { result: count } = await page.send("Runtime.callFunctionOn", {
    objectId: objects.objectId, functionDeclaration: "function () { return this.length; }", returnByValue: true,
  });
  await page.send("Runtime.releaseObjectGroup", { objectGroup });
  return count.value;
}

export const hasNoFiles = (page, what) => until(async () => (await filesIn(page)) === 0, `a page without the file ${what}`);

/** Whether a text is in the memory of the page. The text must never be in a command of the test to this page. */
export const remembers = async (page, text) => (await memoryOf(page)).includes(text);

/** All that is in the memory of the page, as one text. */
export async function memoryOf(page) {
  const { event } = page;
  let all = "";
  page.event = (method, params) => {
    if (method === "HeapProfiler.addHeapSnapshotChunk") all += params.chunk;
    else event(method, params);
  };
  try {
    await page.send("HeapProfiler.collectGarbage");
    await page.send("HeapProfiler.takeHeapSnapshot", { reportProgress: false });
  } finally {
    page.event = event;
  }
  return all;
}
