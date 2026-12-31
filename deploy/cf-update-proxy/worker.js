// Cloudflare Worker: 国内免代理加速代理 oa-info GitHub Releases 更新清单与安装包。
// 防滥用策略：
// 1. 仅放行 oa-info 客户端标识（User-Agent: oa-info/* 且 X-OA-Client: oa-info），拒绝浏览器/爬虫/第三方白嫖；
// 2. 严格正则白名单：仅允许 /latest.json 与 ethanblakes/oa-info 指定 4 平台安装包 .zip；
// 3. 拒绝任意 query 参数防缓存穿透；
// 4. 结合 Cloudflare 边缘缓存与 Zone WAF 限流规则，保护 Worker Paid 额度不被刷爆。

const REPO = "ethanblakes/oa-info";
const GITHUB_RELEASES_BASE = `https://github.com/${REPO}/releases`;
const ALLOWED_DOWNLOAD_RE =
  /^\/download\/(v\d+\.\d+\.\d+(?:-[0-9A-Za-z.]+)?\/oa-info-(?:windows-x86_64|linux-x86_64|macos-aarch64|macos-x86_64)\.zip)$/;

function isAuthorizedClient(request) {
  const ua = request.headers.get("User-Agent") || "";
  const client = request.headers.get("X-OA-Client") || "";
  return ua.startsWith("oa-info/") && client === "oa-info";
}

export default {
  async fetch(request) {
    if (request.method !== "GET" && request.method !== "HEAD") {
      return new Response("Method Not Allowed", { status: 405 });
    }

    if (!isAuthorizedClient(request)) {
      return new Response("Forbidden", { status: 403 });
    }

    const reqUrl = new URL(request.url);
    if (reqUrl.search) {
      return new Response("Bad Request", { status: 400 });
    }
    const pathname = reqUrl.pathname;

    // 1. /latest.json -> 拉取官方 latest.json 并把下载地址重写为当前加速域
    if (pathname === "/latest.json") {
      const upstream = await fetch(`${GITHUB_RELEASES_BASE}/latest/download/latest.json`, {
        headers: { "User-Agent": "oa-info-update-proxy/1.0" },
        redirect: "follow",
        cf: { cacheTtl: 60, cacheEverything: true },
      });
      if (!upstream.ok) {
        return new Response("Upstream unavailable", { status: upstream.status });
      }
      const manifest = await upstream.json();
      if (manifest && manifest.platforms && typeof manifest.platforms === "object") {
        const prefix = `${GITHUB_RELEASES_BASE}/download/`;
        for (const asset of Object.values(manifest.platforms)) {
          if (asset && typeof asset.url === "string" && asset.url.startsWith(prefix)) {
            asset.url = `${reqUrl.origin}/download/${asset.url.slice(prefix.length)}`;
          }
        }
      }
      return new Response(JSON.stringify(manifest, null, 2), {
        status: 200,
        headers: {
          "Content-Type": "application/json; charset=utf-8",
          "Cache-Control": "public, max-age=60",
          "X-Robots-Tag": "noindex, nofollow",
        },
      });
    }

    // 2. /download/<tag>/oa-info-<platform>.zip -> 严格白名单流式转发（支持 Range 断点续传）
    const matched = ALLOWED_DOWNLOAD_RE.exec(pathname);
    if (matched) {
      const rest = matched[1];
      const headers = new Headers({ "User-Agent": "oa-info-update-proxy/1.0" });
      const range = request.headers.get("Range");
      if (range) {
        headers.set("Range", range);
      }
      const upstream = await fetch(`${GITHUB_RELEASES_BASE}/download/${rest}`, {
        method: request.method,
        headers,
        redirect: "follow",
        cf: { cacheTtl: 3600, cacheEverything: !range },
      });
      const respHeaders = new Headers();
      for (const h of ["content-type", "content-length", "content-range", "accept-ranges", "etag"]) {
        const v = upstream.headers.get(h);
        if (v) respHeaders.set(h, v);
      }
      respHeaders.set("Cache-Control", "public, max-age=3600");
      respHeaders.set("X-Robots-Tag", "noindex, nofollow");
      return new Response(upstream.body, {
        status: upstream.status,
        headers: respHeaders,
      });
    }

    return new Response("Not Found", { status: 404 });
  },
};
