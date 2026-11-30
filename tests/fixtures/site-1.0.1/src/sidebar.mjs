// Autogeneration mirrors the rendered directories: one group per directory,
// most holding a single page. This rebuilds the menu from their routes:
// Overview, Apps, Clusters, Envs, one group per `docs/` subdirectory, guides.

/** The class of a link shown below the one before it, as `layout.css` styles it. */
export const CHILD = "trlctl-child";

export function flatten(entries) {
	return entries.flatMap((entry) =>
		entry.type === "link" ? [entry] : flatten(entry.entries),
	);
}

// Where a route under the layout goes in the menu: its section, the place it
// belongs to, and whether it is that place's own page.
function locate(route) {
	const [first, second, third, fourth, fifth, sixth] = route;
	const path = route.join("/");
	if (route.length === 0) return { section: "Overview" };
	if (path === "guide" || path === "catalog/guide")
		return { section: "Guides" };
	if (first === "catalog" && second === "apps" && third) {
		return { section: "Apps", place: third, page: route.length === 3 };
	}
	if (first === "envs" && second) {
		if (third === "apps" && fourth) return { section: "Apps", place: fourth };
		return { section: "Envs", place: second, page: route.length === 2 };
	}
	if (first === "clusters" && second) {
		if (third === "envs" && fourth && fifth === "apps" && sixth) {
			return { section: "Apps", place: sixth, instance: route.length === 7 };
		}
		return { section: "Clusters", place: second, page: route.length === 2 };
	}
	const docs = first === "catalog" ? route.slice(1) : route;
	if (docs[0] === "docs" && docs.length > 2) {
		return {
			section: "Docs",
			place: route.slice(0, route.length - docs.length + 2).join("/"),
			page: docs.length === 3 && docs[2] === "readme",
		};
	}
	return { section: "Docs", place: "" };
}

function group(label, entries, collapsed) {
	return { type: "group", label, entries, collapsed, badge: undefined };
}

// The full label stays readable on hover once the menu truncates it.
function titled(link, extra = {}) {
	return { ...link, attrs: { ...link.attrs, title: link.label, ...extra } };
}

// A place: its page, the documents below it, and whether one of its pages the
// menu leaves out is the current one.
function place() {
	return { page: undefined, links: [], current: false };
}

// An app or an env: its page alone, or a collapsed group of it and the
// documents below it.
function placeEntries(name, { page, links, current }) {
	const own = page && { ...titled(page), isCurrent: page.isCurrent || current };
	if (links.length === 0) return own ? [own] : [];
	const overview = own ? [{ ...own, label: "Overview" }] : [];
	return [
		group(
			page?.label ?? name,
			[...overview, ...links.map((l) => titled(l))],
			true,
		),
	];
}

// A cluster: its page, then its bootstrap and documents, set in below it.
function clusterEntries({ page, links }) {
	return [
		...(page ? [titled(page)] : []),
		...links.map((link) => titled(link, { class: CHILD })),
	];
}

// A `docs/` subdirectory: the title of its `README.md` names the group, and
// the README opens it.
function docsEntries(name, { page, links }) {
	if (!name) return links.map((link) => titled(link));
	const overview = page ? [{ ...titled(page), label: "Overview" }] : [];
	return [
		group(
			page?.label ?? name.split("/").pop(),
			[...overview, ...links.map((link) => titled(link))],
			false,
		),
	];
}

function regroup(links, prefix) {
	const sections = new Map();
	for (const link of links) {
		const route = link.href.slice(prefix.length).split("/").filter(Boolean);
		const where = locate(route);
		if (!sections.has(where.section)) sections.set(where.section, new Map());
		const places = sections.get(where.section);
		const key = where.place ?? "";
		if (!places.has(key)) places.set(key, place());
		const target = places.get(key);
		if (where.instance) target.current ||= Boolean(link.isCurrent);
		else if (where.page) target.page = link;
		else target.links.push(link);
	}
	const places = (section) => [...(sections.get(section) ?? new Map())];
	const section = (label, entries) =>
		entries.length > 0 ? [group(label, entries, false)] : [];
	const envs = places("Envs");
	return [
		...places("Overview").flatMap(([, { links }]) => links),
		...section(
			"Apps",
			places("Apps").flatMap(([name, value]) => placeEntries(name, value)),
		),
		...section(
			"Clusters",
			places("Clusters").flatMap(([, value]) => clusterEntries(value)),
		),
		...(envs.length > 1
			? section(
					"Envs",
					envs.flatMap(([name, value]) => placeEntries(name, value)),
				)
			: []),
		...places("Docs").flatMap(([name, value]) => docsEntries(name, value)),
		...places("Guides").flatMap(([, { links }]) =>
			links.map((link) => titled(link)),
		),
	];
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
