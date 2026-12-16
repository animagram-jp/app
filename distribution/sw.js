const VERSION = "{version}";
const RETAINED = [VERSION];
const PRECACHE = [
    "./calendar/",
    "./calendar/app/app_bg.wasm?v={version}",
    "./calendar/app/app.js?v={version}",
    "./calendar/calendar.css?v={version}",
    "./coc7th/",
    "./coc7th/app/app_bg.wasm?v={version}",
    "./coc7th/app/app.js?v={version}",
    "./coc7th/coc7th.css?v={version}",
    "./",
    "./init.js?v={version}",
    "./js/arena.js?v={version}",
    "./js/connection.js?v={version}",
    "./js/style.js?v={version}",
    "./manifest.json",
    "./worker.js?v={version}",
    "./css/animagram_css.css?v={version}",
    "./css/style.css?v={version}",
    "./font/IBMPlexSans-Regular.woff2?v={version}",
    "./font/IBMPlexSans-SemiBold.woff2?v={version}",
    "./image/animagram.png?v={version}",
];

const PRECACHE_URLS = new Set(PRECACHE.map((path) => new URL(path, self.location.href).href));

self.addEventListener("install", (event) => {
    event.waitUntil(
        caches.open(VERSION).then((cache) =>
            Promise.allSettled(PRECACHE.map((path) => cache.add(path)))
        ).then((results) => {
            const failed = PRECACHE.filter((_, index) => results[index].status === "rejected");
            results.forEach((result, index) => {
                if (result.status === "rejected") {
                    console.warn(`sw: precache failed for ${PRECACHE[index]}`, result.reason);
                }
            });
            if (failed.length > 0) throw new Error(`sw: precache incomplete: ${failed.join(", ")}`);
        }).then(() => self.skipWaiting())
    );
});

self.addEventListener("activate", (event) => {
    event.waitUntil(
        caches.keys()
        .then((keys) => Promise.all(keys.filter((key) => !RETAINED.includes(key)).map((key) => caches.delete(key))))
        .then(() => self.clients.claim())
    );
});

function isolate_cross_origin(response) {
    const headers = new Headers(response.headers);
    headers.set("Cross-Origin-Opener-Policy", "same-origin");
    headers.set("Cross-Origin-Embedder-Policy", "require-corp");
    return new Response(response.body, {
        status: response.status,
        statusText: response.statusText,
        headers,
    });
}

function page_of(url) {
    const page = new URL(url.pathname, url);
    const version = url.searchParams.get("v");
    if (version !== null) page.searchParams.set("v", version);
    return page;
}

self.addEventListener("fetch", (event) => {
    const request = event.request;
    if (request.method !== "GET") return;

    const url = new URL(request.url);
    if (url.origin !== self.location.origin) return;
    url.hash = "";

    if (request.mode === "navigate") {
        const page = page_of(url);
        event.respondWith(
            fetch(request).then((raw_response) => {
                if (raw_response.type === "opaqueredirect") return raw_response;
                const response = isolate_cross_origin(raw_response);
                if (response.ok) {
                    const copy = response.clone();
                    event.waitUntil(caches.open(VERSION).then((cache) => cache.put(page.href, copy)));
                }
                return response;
            }).catch(async (error) => {
                const cache = await caches.open(VERSION);
                const hit = await cache.match(page.href);
                if (hit) return isolate_cross_origin(hit);
                if (!page.pathname.endsWith("/")) {
                    const directory = new URL(url);
                    directory.pathname = `${url.pathname}/`;
                    if (await cache.match(page_of(directory).href)) return Response.redirect(directory.href, 307);
                }
                throw error;
            })
        );
        return;
    }

    const is_precached = PRECACHE_URLS.has(url.href);
    const is_worker = request.destination === "worker" || request.destination === "sharedworker";
    if (!is_precached && !is_worker) return;

    event.respondWith(
        caches.open(VERSION).then(async (cache) => {
            const hit = is_precached ? await cache.match(url.href) : undefined;
            if (hit) return isolate_cross_origin(hit);
            const response = isolate_cross_origin(await fetch(request));
            if (is_precached && response.ok) {
                const copy = response.clone();
                event.waitUntil(cache.put(url.href, copy));
            }
            return response;
        })
    );
});
