import assert from "node:assert/strict";
import { describe, it } from "node:test";
import { renderArgs } from "./example-layout.ts";

describe("renderArgs", () => {
	const args = renderArgs("/tmp/layout", "/site/src/content/docs/example/");
	const after = (flag: string) => args[args.indexOf(flag) + 1];

	it("renders both roles of the copied layout", () => {
		assert.equal(after("--catalog"), "/tmp/layout");
		assert.equal(after("--platform"), "/tmp/layout");
	});

	it("uses the starlight preset with root-absolute links under the example's route", () => {
		assert.equal(after("--preset"), "starlight");
		assert.equal(after("--route-base"), "/example/");
	});

	it("replaces the previous render", () => {
		assert.equal(after("--out"), "/site/src/content/docs/example/");
		assert.ok(args.includes("--clean"));
	});

	it("builds trlctl from the checkout", () => {
		assert.deepEqual(args.slice(0, 1), ["run"]);
		assert.ok(args[args.indexOf("--manifest-path") + 1]?.endsWith("/Cargo.toml"));
		assert.ok(args.includes("--locked"));
	});
});
