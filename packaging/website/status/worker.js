// honkdb.com/status.json, the only address of this Worker: what sources.js found. `scheduled` asks the sources, and `fetch`
// only reads the last answers. Cloudflare allows no other export here.

import { current, round } from "./sources.js";

const KEY = "status";
const HEADERS = {
  "Content-Type": "application/json; charset=utf-8",
  "Content-Security-Policy": "default-src 'none'; frame-ancestors 'none'",
  "Cross-Origin-Resource-Policy": "same-origin",
  "Referrer-Policy": "no-referrer",
  "Strict-Transport-Security": "max-age=31536000",
  "X-Content-Type-Options": "nosniff",
};

export default {
  async fetch(request, env) {
    if (request.method !== "GET" && request.method !== "HEAD") {
      return new Response(null, { status: 405, headers: { ...HEADERS, Allow: "GET, HEAD" } });
    }
    const found = current(await env.STATUS.get(KEY, "json"), Date.now());
    const body = request.method === "HEAD" ? null : JSON.stringify(found);
    return new Response(body, { headers: { ...HEADERS, "Cache-Control": "public, max-age=300" } });
  },

  // One round ends before the next one starts, because each source has PATIENCE. When the store cannot be read, this
  // throws before it writes, so the last answers stay.
  async scheduled(event, env) {
    const before = await env.STATUS.get(KEY, "json");
    await env.STATUS.put(KEY, JSON.stringify(await round(before, fetch, Date.now())));
  },
};
