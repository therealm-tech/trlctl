// The pages trlctl renders link each other by root-absolute routes
// (`/layout/envs/dev/`). This prefixes them with the site's base, before the
// link validator reads them.
import { defineMdastPlugin } from "satteri";

export function prefixBase(url, base) {
	if (!url.startsWith("/") || url.startsWith("//") || base === "/") return url;
	return base.replace(/\/$/, "") + url;
}

export function baseLinks(base) {
	return defineMdastPlugin({
		name: "base-links",
		link(node, ctx) {
			ctx.setField(node, "url", prefixBase(node.url, base));
		},
		definition(node, ctx) {
			ctx.setField(node, "url", prefixBase(node.url, base));
		},
	});
}
