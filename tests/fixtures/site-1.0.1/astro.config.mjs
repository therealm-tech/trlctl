import { satteri } from "@astrojs/markdown-satteri";
import starlight from "@astrojs/starlight";
import { defineConfig } from "astro/config";
import mermaid from "astro-mermaid";
import starlightImageZoom from "starlight-image-zoom";
import starlightLinksValidator from "starlight-links-validator";
import { baseLinks } from "./src/base-links.mjs";
import settings from "./trlctl-site.json" with { type: "json" };

const base = settings.base ?? "/";

export default defineConfig({
	site: settings.site,
	base,
	markdown: {
		processor: satteri({ mdastPlugins: [baseLinks(base)] }),
	},
	integrations: [
		mermaid(),
		starlight({
			title: settings.title,
			routeMiddleware: "./src/route-data.mjs",
			customCss: ["./src/layout.css"],
			sidebar: [{ label: "Layout", items: [{ autogenerate: { directory: "layout" } }] }],
			plugins: [starlightLinksValidator(), starlightImageZoom()],
		}),
	],
});
