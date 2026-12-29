const { spawnSync } = require("node:child_process");
const [cargo, manifest, name, coverage] = process.argv.slice(1);
const args = ["--offline", "--manifest-path", manifest];
const listing = spawnSync(cargo, ["test", ...args, "--", "--list", "--format=terse"], {
  stdio: ["ignore", "pipe", "inherit"],
  encoding: "utf8",
  maxBuffer: 2 * 1024 * 1024,
});
if (listing.status !== 0) process.exit(listing.status ?? 1);
const candidates = listing.stdout
  .split(/\r?\n/)
  .filter((line) => line.endsWith(": test"))
  .map((line) => line.slice(0, -6))
  .filter((title) => title.split("::").at(-1) === name);
if (candidates.length !== 1) {
  console.error("Expected one Cargo test named " + name + ". Found " + candidates.length + ".");
  process.exit(2);
}
const mode = coverage === "yes" ? ["llvm-cov", "--summary-only"] : ["test"];
const result = spawnSync(cargo, [...mode, ...args, "--", candidates[0], "--exact"], {
  stdio: ["ignore", "pipe", "inherit"],
  encoding: "utf8",
  maxBuffer: 2 * 1024 * 1024,
});
if (result.stdout) process.stdout.write(result.stdout);
if (result.status === 0 && !/test result: ok\. 1 passed;/.test(result.stdout)) {
  console.error("Cargo did not run the selected test.");
  process.exit(2);
}
process.exit(result.status ?? 1);
