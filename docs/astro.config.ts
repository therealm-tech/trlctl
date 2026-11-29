import { satteri } from "@astrojs/markdown-satteri";
import starlight from "@astrojs/starlight";
import { defineConfig } from "astro/config";
import mermaid from "astro-mermaid";
import starlightLinksValidator from "starlight-links-validator";
import starlightLlmsTxt from "starlight-llms-txt";
import { baseLinks } from "./src/base-links.ts";
import { buildTarget } from "./src/build-target.ts";
import { llmsVersionNote } from "./src/docs-versions.ts";
import { exampleLayout } from "./src/example-layout.ts";

const base = buildTarget?.current.path ?? "/";
const site = "https://trlctl.therealm.tech";
const llmsDetails = llmsVersionNote(buildTarget, site);

export default defineConfig({
	site,
	base,
	srcDir: buildTarget?.srcDir ?? "./src",
	markdown: {
		processor: satteri({ mdastPlugins: [baseLinks(base)] }),
	},
	integrations: [
		exampleLayout(),
		mermaid(),
		starlight({
			title: "trlctl",
			description:
				"Scaffold, validate and document Git repositories that follow the THEREALM GitOps layout.",
			logo: { src: "./assets/therealm-mark.svg" },
			favicon: "/favicon.svg",
			// The example layout's pages use the styles of the site `trlctl docs site` creates.
			customCss: ["./src/styles/theme.css", "../src/docs/site/src/layout.css"],
			components: {
				Banner: "./src/components/Banner.astro",
				SocialIcons: "./src/components/SocialIcons.astro",
			},
			social: [
				{
					icon: "github",
					label: "GitHub",
					href: "https://github.com/therealm-tech/trlctl",
				},
			],
			sidebar: [
				{ label: "Guides", items: [{ autogenerate: { directory: "guides" } }] },
				{ label: "Reference", items: [{ autogenerate: { directory: "reference" } }] },
				{
					label: "Example layout",
					collapsed: true,
					items: [{ autogenerate: { directory: "example" } }],
				},
			],
			plugins: [
				starlightLinksValidator(),
				starlightLlmsTxt(llmsDetails === undefined ? {} : { details: llmsDetails }),
			],
		}),
	],
});
