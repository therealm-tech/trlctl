// Autogeneration mirrors the rendered directories: one group per directory,
// most holding a single page. This regroups its links by the place they
// document, which their routes name.

const SECTIONS = ["Apps", "Envs", "Clusters", "Docs"];

export function flatten(entries) {
	return entries.flatMap((entry) =>
		entry.type === "link" ? [entry] : flatten(entry.entries),
	);
}

// The section of a route under the layout, the places leading to it, and
// whether it is the page of the last one rather than a document below it.
function locate(route) {
	const [first, second, third, fourth, ...rest] = route;
	if (first === "envs" && second) {
		return ["Envs", [second], route.length === 2];
	}
	if (first === "clusters" && second) {
		if (third === "envs" && fourth) {
			return ["Clusters", [second, fourth], rest.length === 0];
		}
		return ["Clusters", [second], route.length === 2];
	}
	if (first === "catalog" && second === "apps" && third) {
		return ["Apps", [third], route.length === 3];
	}
	return ["Docs", [], false];
}

function node() {
	return { page: undefined, places: new Map(), links: [] };
}

function group(label, entries, collapsed) {
	return { type: "group", label, entries, collapsed, badge: undefined };
}

function entry(name, { page, places, links }, depth) {
	if (page && places.size === 0 && links.length === 0) return page;
	return group(
		page?.label ?? name,
		[
			...(page ? [{ ...page, label: "Overview" }] : []),
			...[...places].map(([child, value]) => entry(child, value, depth + 1)),
			...links,
		],
		depth === 0,
	);
}

function regroup(links, prefix) {
	const sections = new Map(SECTIONS.map((label) => [label, node()]));
	const top = [];
	for (const link of links) {
		const route = link.href.slice(prefix.length).split("/").filter(Boolean);
		if (route.length === 0) {
			top.push(link);
			continue;
		}
		const [section, places, isPage] = locate(route);
		let target = sections.get(section);
		for (const place of places) {
			if (!target.places.has(place)) target.places.set(place, node());
			target = target.places.get(place);
		}
		if (isPage) target.page = link;
		else target.links.push(link);
	}
	for (const [label, { places, links }] of sections) {
		const entries = [
			...[...places].map(([name, value]) => entry(name, value, 0)),
			...links,
		];
		if (entries.length > 0) top.push(group(label, entries, false));
	}
	return top;
}

/**
 * Replaces each top-level group holding only pages under `prefix`, the route
 * of the rendered layout, with their regrouping; other entries stay.
 */
export function layoutSidebar(sidebar, prefix) {
	return sidebar.flatMap((entry) => {
		const links = flatten([entry]);
		return entry.type === "group" &&
			links.length > 0 &&
			links.every((link) => link.href.startsWith(prefix))
			? regroup(links, prefix)
			: [entry];
	});
}
