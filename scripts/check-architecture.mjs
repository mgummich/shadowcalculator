import { readFileSync, readdirSync, statSync } from "node:fs";
import { join, relative } from "node:path";

const root = process.cwd();
const internalPrefix = "@opensun/";

const allowed = new Map([
  ["@opensun/data-model", new Set()],
  ["@opensun/geometry", new Set()],
  ["@opensun/solar", new Set()],
  ["@opensun/provider-osm", new Set(["@opensun/data-model"])],
  ["@opensun/provider-overture", new Set(["@opensun/data-model"])],
  ["@opensun/provider-cityjson", new Set(["@opensun/data-model"])],
  ["@opensun/terrain", new Set(["@opensun/data-model", "@opensun/geometry"])],
  ["@opensun/shadow-cpu", new Set(["@opensun/data-model", "@opensun/geometry", "@opensun/solar", "@opensun/terrain"])],
  ["@opensun/analysis", new Set(["@opensun/data-model", "@opensun/geometry", "@opensun/provider-cityjson", "@opensun/provider-osm", "@opensun/provider-overture", "@opensun/shadow-cpu", "@opensun/terrain"])],
  ["@opensun/web", new Set(["@opensun/analysis", "@opensun/data-model", "@opensun/geometry", "@opensun/shadow-cpu", "@opensun/solar", "@opensun/terrain"])],
]);

const packageDirs = [
  ...readdirSync(join(root, "packages"), { withFileTypes: true })
    .filter((entry) => entry.isDirectory())
    .map((entry) => join(root, "packages", entry.name)),
  join(root, "apps", "web"),
];

const failures = [];

for (const dir of packageDirs) {
  const manifestPath = join(dir, "package.json");
  const manifest = JSON.parse(readFileSync(manifestPath, "utf8"));
  const packageName = manifest.name;
  const permitted = allowed.get(packageName);

  if (!permitted) {
    failures.push(`${relative(root, manifestPath)}: package ${packageName} is missing from architecture policy`);
    continue;
  }

  const deps = { ...manifest.dependencies, ...manifest.devDependencies };
  for (const dependency of Object.keys(deps)) {
    if (dependency.startsWith(internalPrefix) && !permitted.has(dependency)) {
      failures.push(`${packageName}: forbidden dependency ${dependency}`);
    }
  }

  const src = join(dir, "src");
  if (statSafe(src)?.isDirectory()) scanSource(src, failures);
}

if (failures.length > 0) {
  console.error("Architecture check failed:\n" + failures.map((failure) => `- ${failure}`).join("\n"));
  process.exit(1);
}

console.log("Architecture check passed.");

function scanSource(dir, out) {
  for (const entry of readdirSync(dir, { withFileTypes: true })) {
    const path = join(dir, entry.name);
    if (entry.isDirectory()) {
      scanSource(path, out);
      continue;
    }
    if (!/\.(?:ts|tsx)$/.test(entry.name)) continue;

    const source = readFileSync(path, "utf8");
    const matches = source.matchAll(/(?:from\s+["']|import\s*\(\s*["'])(@opensun\/[^"']+)["']/g);
    for (const match of matches) {
      const specifier = match[1];
      if (specifier.split("/").length > 2) {
        out.push(`${relative(root, path)}: deep package import ${specifier}`);
      }
    }
  }
}

function statSafe(path) {
  try {
    return statSync(path);
  } catch {
    return undefined;
  }
}
