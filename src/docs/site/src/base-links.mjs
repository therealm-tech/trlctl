// The pages trlctl renders link each other by root-absolute routes
// (`/layout/envs/dev/`), in Markdown and in raw HTML. This prefixes them with
// the site's base, before the link validator reads them.
import { defineMdastPlugin } from "satteri";

export function prefixBase(url, base) {
	if (!url.startsWith("/") || url.startsWith("//") || base === "/") return url;
	return base.replace(/\/$/, "") + url;
}

const URL_ATTRIBUTE = /\b(href|src)=(["'])(.*?)\2/g;

// The Markdown processor keeps raw HTML as text, so its links are rewritten
// in place.
export function prefixHtml(html, base) {
	return html.replace(
		URL_ATTRIBUTE,
		(_, name, quote, url) => `${name}=${quote}${prefixBase(url, base)}${quote}`,
	);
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
		html(node, ctx) {
			ctx.setField(node, "value", prefixHtml(node.value, base));
		},
	});
}
