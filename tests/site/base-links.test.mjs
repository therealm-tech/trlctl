import assert from "node:assert/strict";
import { test } from "node:test";
import { prefixBase, prefixHtml } from "../../src/docs/site/src/base-links.mjs";

test("prefixes root-absolute links only", () => {
	assert.equal(
		prefixBase("/layout/envs/dev/", "/gitops/"),
		"/gitops/layout/envs/dev/",
	);
	assert.equal(prefixBase("../dev/", "/gitops/"), "../dev/");
	assert.equal(
		prefixBase("//cdn.example.com/a.js", "/gitops/"),
		"//cdn.example.com/a.js",
	);
	assert.equal(prefixBase("/layout/", "/"), "/layout/");
});

test("prefixes the links of raw HTML", () => {
	assert.equal(
		prefixHtml(
			`<a class="dir" href="/layout/catalog/apps/x/">x</a> <img src='/layout/a.png'> <a href="https://github.com/o/r">r</a>`,
			"/gitops/",
		),
		`<a class="dir" href="/gitops/layout/catalog/apps/x/">x</a> <img src='/gitops/layout/a.png'> <a href="https://github.com/o/r">r</a>`,
	);
});
