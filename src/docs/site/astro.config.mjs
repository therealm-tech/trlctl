import { satteri } from "@astrojs/markdown-satteri";
import starlight from "@astrojs/starlight";
import { defineConfig } from "astro/config";
import mermaid from "astro-mermaid";
import starlightLinksValidator from "starlight-links-validator";
import starlightLlmsTxt from "starlight-llms-txt";
import { baseLinks } from "./src/base-links.mjs";
import settings from "./trlctl-site.json" with { type: "json" };

const base = settings.base ?? "/";
// llms.txt lists absolute URLs: the plugin fails the build when `site` is unset.
const llmsTxt = settings.site ? [starlightLlmsTxt()] : [];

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
			plugins: [starlightLinksValidator(), ...llmsTxt],
		}),
	],
});
