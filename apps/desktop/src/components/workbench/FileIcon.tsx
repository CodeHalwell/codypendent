import type { CSSProperties } from "react";
import { fileExtensions, fileNames, folderNames } from "material-icon-theme/dist/material-icons.json";
import "./fileIcon.css";

const files = import.meta.glob<string>("../../../node_modules/material-icon-theme/icons/*.svg", {
  eager: true, query: "?raw", import: "default",
});
const icons = new Map(Object.entries(files).map(([file, svg]) => [
  file.split("/").at(-1)!.replace(/(?:\.clone)?\.svg$/, ""), "data:image/svg+xml," + encodeURIComponent(svg),
]));

function lookup(entries: Record<string, string>) {
  return new Map(Object.entries(entries).map(([key, id]) => [key.toLowerCase(), id]));
}

const filenames = lookup({
  "cargo.toml": "rust", "cargo.lock": "rust", "rust-toolchain.toml": "rust", "rustfmt.toml": "rust",
  "pipfile.lock": "python-misc", "build.gradle.kts": "gradle", "settings.gradle.kts": "gradle",
  ...fileNames,
});
const extensions = lookup(fileExtensions);
const folders = lookup(folderNames);

function match(path: string, names: Map<string, string>) {
  const parts = path.toLowerCase().split(/[/\\]/);
  const name = parts.at(-1) ?? "";
  const pair = parts.slice(-2).join("/");
  return { name, icon: names.get(pair) ?? names.get(name) };
}

export function fileIcon(path: string) {
  if (/(?:^|[/\\])\.github[/\\]workflows[/\\][^/\\]+\.ya?ml$/i.test(path)) return "github-actions-workflow";
  const { name, icon } = match(path, filenames);
  if (icon) return icon;
  if (/^(?:dockerfile|containerfile)(?:\.|$)/.test(name)) return "docker";
  if (name.startsWith(".env.")) return "tune";
  if (name.startsWith(".") && extensions.has(name)) return extensions.get(name)!;
  const suffixes = name.split(".").slice(1).slice(-3);
  while (suffixes.length) {
    const id = extensions.get(suffixes.join("."));
    if (id) return id;
    suffixes.shift();
  }
  return "file";
}

export function folderIcon(path: string, expanded: boolean, root = false) {
  const folder = root ? "folder-root" : match(path, folders).icon ?? "folder";
  return expanded ? folder + "-open" : folder;
}

function Glyph({ name, size }: { name: string; size: number }) {
  const dark = icons.get(name) ?? icons.get("file");
  const light = icons.get(name + "_light");
  const style = {
    width: size, height: size, "--glyph-url": `url("${dark}")`,
    "--glyph-light": light && `url("${light}")`,
  } as CSSProperties;
  return <span className="wb-file-icon" data-icon={name} style={style} aria-hidden />;
}

type IconProps = { path: string; size?: number };

export function FileGlyph({ path, size = 17 }: IconProps) {
  return <Glyph name={fileIcon(path)} size={size} />;
}

export function FolderGlyph({ path, expanded, root, size = 18 }: IconProps & { expanded: boolean; root?: boolean }) {
  return <Glyph name={folderIcon(path, expanded, root)} size={size} />;
}
