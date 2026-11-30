// Pages link each other by root-absolute paths (`/guides/metrics/`), which stay
// the same in every version. This prefixes them with the base the version is
// built under, before the link validator reads them, in Markdown and in the
// raw HTML of the example layout's pages.
import { defineMdastPlugin } from "satteri";

export function prefixBase(url: string, base: string): string {
	if (!url.startsWith("/") || url.startsWith("//") || base === "/") return url;
	return base.replace(/\/$/, "") + url;
}

const URL_ATTRIBUTE = /\b(href|src)=(["'])(.*?)\2/g;

// The Markdown processor keeps raw HTML as text, so its links are rewritten
// in place.
export function prefixHtml(html: string, base: string): string {
	return html.replace(
		URL_ATTRIBUTE,
		(_, name: string, quote: string, url: string) =>
			`${name}=${quote}${prefixBase(url, base)}${quote}`,
	);
}

export function baseLinks(base: string) {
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
