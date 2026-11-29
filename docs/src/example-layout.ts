// The "Example layout" section: the specification's worked example, rendered
// with the `starlight` preset by the trlctl of the sources being built, so the
// link validator checks every link the preset writes.
import { execFileSync } from "node:child_process";
import { cpSync, mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import type { AstroIntegration } from "astro";

export const EXAMPLE_ROUTE = "/example/";

export function renderArgs(repo: string, layout: string, out: string): string[] {
	return [
		"run",
		"--manifest-path",
		join(repo, "Cargo.toml"),
		"--locked",
		"--quiet",
		"--",
		"docs",
		"render",
		"--catalog",
		layout,
		"--platform",
		layout,
		"--preset",
		"starlight",
		"--out",
		out,
		"--clean",
		"--route-base",
		EXAMPLE_ROUTE,
	];
}

/**
 * Renders a copy of the fixture taken outside any Git checkout: inside one,
 * `validate` would compare the example's `repo.platform` with that checkout's
 * remote (§9) and refuse the layout.
 */
function renderExample(repo: string, out: string): void {
	const dir = mkdtempSync(join(tmpdir(), "trlctl-example-"));
	try {
		const layout = join(dir, "example");
		cpSync(join(repo, "tests", "fixtures", "example"), layout, { recursive: true });
		execFileSync("cargo", renderArgs(repo, layout, out), {
			stdio: ["ignore", "ignore", "inherit"],
		});
	} finally {
		rmSync(dir, { recursive: true, force: true });
	}
}

/**
 * `srcDir` is `docs/src` of the repository being built: the checkout, or a
 * version staged by `scripts/build.ts` with its tag's crate and fixture.
 */
export function exampleLayout(): AstroIntegration {
	return {
		name: "trlctl-example-layout",
		hooks: {
			"astro:config:setup": ({ command, config, logger }) => {
				if (command !== "dev" && command !== "build") return;
				const repo = fileURLToPath(new URL("../../", config.srcDir));
				const out = fileURLToPath(new URL("content/docs/example/", config.srcDir));
				renderExample(repo, out);
				logger.info(`example.rendered repo=${JSON.stringify(repo)} out=${JSON.stringify(out)}`);
			},
		},
	};
}
