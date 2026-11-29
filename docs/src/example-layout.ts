// The "Example layout" section: the worked example of the specification,
// rendered by the trlctl of this checkout with the `starlight` preset, so the
// link validator checks every link the preset writes.
import { execFileSync } from "node:child_process";
import { cpSync, mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import type { AstroIntegration } from "astro";

const repoDir = resolve(dirname(fileURLToPath(import.meta.url)), "..", "..");
const fixture = join(repoDir, "tests", "fixtures", "example");

export function renderArgs(layout: string, out: string): string[] {
	return [
		"run",
		"--manifest-path",
		join(repoDir, "Cargo.toml"),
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
		"/example/",
	];
}

/**
 * Renders a copy of the fixture taken outside this Git checkout: inside it,
 * `validate` would compare the example's `repo.platform` with the checkout of
 * trlctl itself (§9) and refuse the layout.
 */
function renderExample(out: string): void {
	const dir = mkdtempSync(join(tmpdir(), "trlctl-example-"));
	try {
		const layout = join(dir, "example");
		cpSync(fixture, layout, { recursive: true });
		execFileSync("cargo", renderArgs(layout, out), { stdio: ["ignore", "ignore", "inherit"] });
	} finally {
		rmSync(dir, { recursive: true, force: true });
	}
}

export function exampleLayout(): AstroIntegration {
	return {
		name: "trlctl-example-layout",
		hooks: {
			"astro:config:setup": ({ command, config, logger }) => {
				if (command !== "dev" && command !== "build") return;
				const out = fileURLToPath(new URL("content/docs/example/", config.srcDir));
				renderExample(out);
				logger.info(`example.rendered out=${JSON.stringify(out)}`);
			},
		},
	};
}
