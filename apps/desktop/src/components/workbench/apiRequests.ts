export const methods = ["GET", "POST", "PUT", "PATCH", "DELETE", "HEAD", "OPTIONS"];
export const blank = { method: "GET", url: "", headers: "", body: "", graph: false, variables: "" };
export type Draft = typeof blank;
export interface Entry { group: string; name: string; request: Draft }
type Variables = Map<string, string>;
const token = /\{\{([A-Za-z_][\w.-]{0,79})\}\}/g;
const variable = /^\{\{[A-Za-z_][\w.-]{0,79}\}\}$/;

function variables(text: string) {
  const vars: Variables = new Map();
  for (const line of text.split(/\r?\n/)) {
    if (!line.trim()) continue;
    const pair = line.match(/^([A-Za-z_][\w.-]{0,79})=(.*)$/);
    if (!pair) throw Error("Use NAME=value on each environment line.");
    if (vars.has(pair[1])) throw Error("An environment key is defined twice.");
    vars.set(pair[1], pair[2]);
  }
  return vars;
}

function expand(value: string, vars: Variables, url = false) {
  let length = value.length;
  return value.replace(token, (match, key: string, offset: number) => {
    const replacement = vars.get(key);
    if (!replacement) throw Error("Missing environment variable " + key + ".");
    const encoded = url && offset !== 0 ? encodeURIComponent(replacement) : replacement;
    length += encoded.length - match.length;
    if (length > 1024 * 1024) throw Error("Expanded request exceeds 1 MiB.");
    return encoded;
  });
}

export function canSendBody({ method, graph }: Draft) {
  return graph || (method !== "GET" && method !== "HEAD");
}

function graphBody(data: Draft, vars: Variables) {
  if (!data.body.trim()) throw Error("Enter a GraphQL query or mutation.");
  let values: unknown;
  try {
    values = JSON.parse(expand(data.variables.trim() || "{}", vars));
  } catch (err) {
    if (!(err instanceof SyntaxError)) throw err;
    throw Error("GraphQL variables must be valid JSON.");
  }
  if (!values || Array.isArray(values) || typeof values !== "object")
    throw Error("Enter a JSON object for GraphQL variables.");
  return JSON.stringify({ query: data.body, variables: values });
}

export function resolveRequest(data: Draft, environment: string) {
  const vars = variables(environment);
  const url = expand(data.url.trim(), vars, true);
  let headers = expand(data.headers, vars);
  if (data.graph && !/^\s*content-type\s*:/im.test(headers))
    headers = (headers.trimEnd() + "\nContent-Type: application/json").trimStart();
  const body = data.graph ? graphBody(data, vars) : canSendBody(data) ? expand(data.body, vars) : "";
  return { method: data.graph ? "POST" : data.method, url, headers, body };
}

function safeUrl(input: string) {
  const address = input.replace(/^\{\{[A-Za-z_][\w.-]*\}\}(?=\/|$|\?)/, "https://template.invalid");
  const parsed = URL.canParse(address) ? new URL(address) : null;
  if (!parsed || !["http:", "https:"].includes(parsed.protocol) || parsed.username || parsed.password || parsed.hash)
    throw Error("Save a complete URL without embedded credentials or fragments.");
  for (const value of parsed.searchParams.values())
    if (value && !variable.test(value)) throw Error("Replace literal query values with {{variables}} before saving.");
}

function safeHeaders(raw: string) {
  for (const line of raw.split(/\r?\n/)) {
    if (!line.trim()) continue;
    if (/^(?:content-type|accept)\s*:\s*[\w*.+/-]+(?:;\s*charset=[\w-]+)?$/i.test(line)) continue;
    const field = line.match(/^[\w-]+\s*:\s*(?:(?:Bearer|Basic)\s+)?(.*)$/i);
    if (!field || !variable.test(field[1].trim())) throw Error("Replace private header values with {{variables}} before saving.");
  }
}

export function saveable({ group, name, request }: Entry, includeBody: boolean): Entry {
  if (!name.trim() || !group.trim()) throw Error("Name the request and its collection.");
  safeUrl(request.url.trim());
  safeHeaders(request.headers);
  const body = includeBody && canSendBody(request) ? request.body : "";
  const vars = includeBody && request.graph ? request.variables : "";
  return { group: group.trim(), name: name.trim(), request: { ...request, url: request.url.trim(), body, variables: vars } };
}

function validEntry(entry: Entry) {
  return typeof entry?.group === "string" && typeof entry.name === "string"
    && methods.includes(entry.request?.method)
    && Object.keys(blank).every(key => typeof entry.request[key as keyof Draft] === typeof blank[key as keyof Draft]);
}

export function readCollection(key: string): Entry[] {
  const data = JSON.parse(localStorage.getItem(key) ?? "[]");
  if (!Array.isArray(data) || data.length > 200 || !data.every(validEntry))
    throw Error("Cannot read this project’s saved API collection.");
  return data;
}

export function persist(key: string, records: Entry[]) {
  const encoded = JSON.stringify(records);
  if (records.length > 200 || encoded.length > 1024 * 1024)
    throw Error("Collections are limited to 200 requests or 1 MiB per project.");
  localStorage.setItem(key, encoded);
}

type Item = Record<string, unknown>;
function object(value: unknown): Item {
  return value && typeof value === "object" && !Array.isArray(value) ? (value as Item) : {};
}

function queryParams(item: Item, operation: Item) {
  const required = new Set<string>();
  for (const params of [item.parameters, operation.parameters]) {
    if (!Array.isArray(params)) continue;
    for (const field of params) {
      const { name, required: mandatory, in: location } = object(field);
      if (mandatory && location === "query" && typeof name === "string" && /^[A-Za-z_][\w.-]{0,79}$/.test(name)) required.add(name);
    }
  }
  return Array.from(required, key => key + "={{" + key + "}}").join("&");
}

function toOperation(path: string, item: Item, method: string, operation: Item): Entry {
  const query = queryParams(item, operation);
  const url = "{{BASE_URL}}" + path.replace(/\{([\w.-]+)\}/g, "{{$1}}") + (query ? "?" + query : "");
  const hasJson = Object.hasOwn(object(object(operation.requestBody).content), "application/json");
  const label = operation.summary ?? operation.operationId;
  const name = method + " " + path + (typeof label === "string" ? " · " + label.slice(0, 100) : "");
  return { name, group: "OpenAPI", request: { ...blank, url, method, headers: hasJson ? "Content-Type: application/json" : "" } };
}

function documentSpec(text: string) {
  if (new TextEncoder().encode(text).length > 1024 * 1024) throw Error("Open a JSON document up to 1 MiB.");
  let spec: Item;
  try { spec = object(JSON.parse(text)); }
  catch { throw Error("Paste an OpenAPI 3 JSON document."); }
  if (!String(spec.openapi).startsWith("3.")) throw Error("Expected OpenAPI version 3.");
  return spec;
}

export function openApiOperations(text: string) {
  const spec = documentSpec(text);
  const entries: Entry[] = [];
  for (const [path, value] of Object.entries(object(spec.paths))) {
    if (!/^\/(?!\/)/.test(path) || /[\s?#\\]/.test(path) || path.includes("{{") || path.length > 2048) continue;
    const item = object(value);
    for (const method of methods) {
      const operation = item[method.toLowerCase()];
      if (!operation || typeof operation !== "object") continue;
      if (entries.length >= 500) throw Error("Import up to 500 operations at a time.");
      entries.push(toOperation(path, item, method, object(operation)));
    }
  }
  if (!entries.length) throw Error("No supported operations found.");
  return entries;
}
