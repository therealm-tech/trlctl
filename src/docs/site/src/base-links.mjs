// The pages trlctl renders link each other by root-absolute routes
// (`/layout/envs/dev/`), in Markdown and in raw HTML. This prefixes them with
// the site's base, before the link validator reads them.
import { defineMdastPlugin } from "satteri";
import { prefixBase, prefixHtml } from "./links.mjs";

export function baseLinks(base) {
	return defineMdastPlugin({
		name: "base-links",
		link(node, ctx) {
			ctx.setField(node, "url", prefixBase(node.url, base));
		},
		definition(node, ctx) {
			ctx.setField(node, "url", prefixBase(node.url, base));
		},
		html(node, ctx) {
			ctx.setField(node, "value", prefixHtml(node.value, base));
		},
	});
}
