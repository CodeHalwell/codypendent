import kelp from "./kelp.json";
import mulberry from "./mulberry.json";
import { parseExtension, type Extension } from "./extensionLibrary.js";

const bundles: Omit<Extension, "version">[] = [
  {
    id: "react-quality", title: "React quality", description: "Check a component with the keyboard, a slow network and rapid prop changes.",
    panel: {
      title: "React quality", description: "Walk through one user interaction in both themes.",
      checklist: ["Tab through the controls and check focus after closing dialogs", "Simulate loading, an empty result and a failed request", "Switch inputs before the first request resolves"],
    },
    commands: [
      { name: "audit", title: "Review a component", prompt: "Review $ARGUMENTS for missing accessible names, stale effects and lost focus. Give a reproducible user action and line reference for each confirmed issue. Do not edit." },
      { name: "test", title: "Draft an interaction test", prompt: "Draft a focused test for $ARGUMENTS using the project's React test helpers. Include an out-of-order response and keyboard navigation. Show the proposed test first." },
      { name: "browser", title: "Open the browser", pane: "browser" },
    ],
  },
  {
    id: "rust", title: "Rust review", description: "Trace ownership, error handling and cancellation across async boundaries.",
    panel: {
      title: "Rust review", description: "Follow the changed path through a crate.",
      checklist: ["Inspect lock scopes across awaits", "Exercise error propagation and cancellation", "Check the affected crate with Clippy"],
    },
    commands: [
      { name: "trace", title: "Trace a Rust call path", prompt: "Trace $ARGUMENTS from caller to cleanup. Flag potential panics, lock guards held across await and cancelled work that leaks resources. Cite the code and propose a focused Rust test. Do not edit." },
      { name: "tasks", title: "Inspect build tasks", pane: "tasks" },
    ],
  },
  {
    id: "python", title: "Python tests", description: "Design pytest fixtures and parametrized cases around a Python function.",
    panel: {
      title: "Python tests", description: "Keep each test isolated.",
      checklist: ["Cover an input at the boundary", "Replace live services with fixtures", "Run one test independently of the suite"],
    },
    commands: [
      { name: "cases", title: "Plan pytest coverage", prompt: "Read $ARGUMENTS and the nearest tests. Draft pytest cases for boundary values and failure recovery. Prefer parametrization and use local fixtures for files and network dependencies. Do not edit." },
      { name: "tests", title: "Open the test explorer", pane: "tests" },
    ],
  },
  {
    id: "api", title: "API contracts", description: "Compare routes with documented request and response shapes.",
    panel: {
      title: "API contracts", description: "Inspect an endpoint and try a local request.",
      checklist: ["Compare required fields with the handler", "Check 2xx and 4xx response shapes", "Verify pagination or empty collections"],
    },
    commands: [
      { name: "contract", title: "Compare an endpoint with its spec", prompt: "Compare $ARGUMENTS with the local API specification. Identify mismatched fields, types and status codes. Draft a sample request with placeholder credentials. Do not send requests or change files." },
      { name: "client", title: "Open the REST client", pane: "rest" },
    ],
  },
  {
    id: "ops", title: "Release checks", description: "Plan container rollout checks and a rollback before shipping.",
    panel: {
      title: "Release checks", description: "Prepare a release from the checkout.",
      checklist: ["Record image and configuration changes", "Check startup and health probes", "Identify the previous working release and rollback criteria"],
    },
    commands: [
      { name: "plan", title: "Draft release checks", prompt: "Review local deployment definitions and the diff for $ARGUMENTS. Draft smoke checks, monitoring signals and rollback criteria. Do not print secrets, connect to services or deploy." },
      { name: "targets", title: "Open Docker and SSH", pane: "environments" },
    ],
  },
  {
    id: "sql", title: "SQLite plans", description: "Explore indexes and query plans with read-only examples.",
    commands: [
      { name: "explain", title: "Plan query analysis", prompt: "Inspect $ARGUMENTS for SQLite joins or filters that may scan a large table. Draft an EXPLAIN QUERY PLAN statement using placeholders and explain what to look for. Do not modify databases." },
      { name: "open", title: "Open the SQL console", pane: "database" },
    ],
  },
];

export const catalog = [
  ...bundles.map(bundle => ({ version: 1, ...bundle })),
  kelp, mulberry,
].map(bundle => parseExtension(JSON.stringify(bundle)));
