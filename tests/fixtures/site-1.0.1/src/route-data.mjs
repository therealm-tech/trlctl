import { defineRouteMiddleware } from "@astrojs/starlight/route-data";
import { flatten, layoutSidebar } from "./sidebar.mjs";

const prefix = `${import.meta.env.BASE_URL.replace(/\/$/, "")}/layout/`;

export const onRequest = defineRouteMiddleware((context) => {
	const route = context.locals.starlightRoute;
	route.sidebar = layoutSidebar(route.sidebar, prefix);
	// Starlight derives these from the sidebar before this middleware runs.
	const { prev, next } = route.pagination;
	const links = flatten(route.sidebar);
	const current = links.findIndex((link) => link.isCurrent);
	if ((prev || next) && current >= 0) {
		route.pagination = { prev: links[current - 1], next: links[current + 1] };
	}
});
