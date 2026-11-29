// How `base-links.mjs` prefixes a link with the site's base, without its
// Markdown dependencies, so its tests run without the site installed.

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
