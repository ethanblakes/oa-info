export default {
  worker: {
    name: "oa-info-update-proxy",
    entrypoint: "./worker.js",
    compatibilityDate: "2026-12-01",
    domains: ["oa-update.ppzhuya.com"],
  },
};
