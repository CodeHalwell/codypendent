import { render } from "@testing-library/react";
import { expect, it } from "vitest";
import { FileGlyph, FolderGlyph, fileIcon, folderIcon } from "../src/components/workbench/FileIcon.js";

it("matches exact names, parent directories and compound extensions before generic suffixes", () => {
  const examples = {
    "src/interpreter.PY": "python", "types.pyi": "python", "analysis.ipynb": "jupyter",
    "pyproject.toml": "python-misc", "requirements.txt": "python-misc", "Cargo.toml": "rust",
    "ui\\App.tsx": "react_ts", "api.d.ts": "typescript-def", "App.test.ts": "test-ts",
    "package.json": "nodejs", "Makefile": "makefile", "Dockerfile.web": "docker",
    ".gitignore": "git", ".env.local": "tune", "projects/.config/graphqlrc.json": "graphql",
    ".github/workflows/ci.yml": "github-actions-workflow", "photo.PNG": "image", "sheet.CSV": "table",
    "sample.sln.dotsettings.user": "settings", ".ncurc.js": "dependencies-update",
    "constructor": "file", "src/toString": "file", "payload.zzunknown": "file",
  };
  for (const [path, icon] of Object.entries(examples)) expect(fileIcon(path), path).toBe(icon);
  expect(folderIcon(".github/workflows", true)).toBe("folder-gh-workflows-open");
  expect(folderIcon("src", false)).toBe("folder-src");
  expect(folderIcon("src", true, true)).toBe("folder-root-open");
});

it("uses trusted bundled icons, including light variants, without copying filenames into URLs", () => {
  const view = render(<><FileGlyph path="main.py" /><FileGlyph path="app.toml" />
    <FolderGlyph path="tests" expanded /><FileGlyph path="url(javascript:bad)" /></>);
  const icons = [...view.container.querySelectorAll<HTMLElement>("[data-icon]")];
  expect(icons.map(node => node.dataset.icon)).toEqual(["python", "toml", "folder-test-open", "file"]);
  for (const node of icons) {
    expect(node.getAttribute("aria-hidden")).toBe("true");
    expect(node.style.getPropertyValue("--glyph-url")).toContain("data:image/svg+xml,%3Csvg");
    expect(node.style.getPropertyValue("--glyph-url")).not.toMatch(/javascript|https?:\/\//);
  }
  const light = icons[1].style.getPropertyValue("--glyph-light");
  expect(light).toContain("data:image/svg+xml,%3Csvg");
  expect(light).not.toBe(icons[1].style.getPropertyValue("--glyph-url"));
});
