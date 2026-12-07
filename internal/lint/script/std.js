// The built-in module `kestrel:std`: pure helpers for script rules (see docs/CUSTOM_RULES.md).

/** `displayName` -> `display_name`, `parseHTTPResponse` -> `parse_http_response`. */
export function camelToSnake(s) {
  s = String(s);
  let out = "";
  for (let i = 0; i < s.length; i++) {
    const c = s[i];
    const upper = c >= "A" && c <= "Z";
    if (upper && i > 0) {
      const prev = s[i - 1], next = s[i + 1];
      const prevLowerOrDigit = (prev >= "a" && prev <= "z") || (prev >= "0" && prev <= "9");
      const prevUpper = prev >= "A" && prev <= "Z";
      const nextLower = next !== undefined && next >= "a" && next <= "z";
      if (prevLowerOrDigit || (prevUpper && nextLower)) out += "_";
    }
    out += upper ? c.toLowerCase() : c;
  }
  return out;
}

/** `created_at` -> `createdAt`, `USER_ID` -> `userId`; leading underscores are kept. */
export function snakeToCamel(s) {
  s = String(s);
  const lead = s.match(/^_*/)[0];
  const parts = s.slice(lead.length).split("_").filter((p) => p !== "");
  return lead + parts.map((p, i) => {
    const lower = p === p.toUpperCase() ? p.toLowerCase() : p;
    return i === 0 ? lower.charAt(0).toLowerCase() + lower.slice(1) : lower.charAt(0).toUpperCase() + lower.slice(1);
  }).join("");
}

/** `MAX_SIZE`, `A1`: upper-case words separated by single underscores. */
export function isScreamingSnake(s) {
  return /^[A-Z][A-Z0-9]*(_[A-Z0-9]+)*$/.test(String(s));
}

/** `displayName`, `id`: lower camel case, letters and digits only. */
export function isCamel(s) {
  return /^[a-z][a-zA-Z0-9]*$/.test(String(s));
}
