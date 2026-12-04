/**
 * Minimal allow-list HTML sanitizer for content rendered with
 * dangerouslySetInnerHTML (AI markdown output and OCR table markup).
 *
 * The webview runs with a Tauri IPC bridge, so any injected script or event
 * handler can reach privileged commands. Everything that is not explicitly
 * allowed below is removed (dangerous containers) or unwrapped (unknown tags).
 */

const ALLOWED_TAGS = new Set([
  "a", "b", "strong", "i", "em", "u", "s", "del", "mark", "sub", "sup",
  "code", "pre", "kbd", "br", "hr", "p", "div", "span", "blockquote",
  "ul", "ol", "li", "table", "thead", "tbody", "tfoot", "tr", "td", "th",
  "caption", "h1", "h2", "h3", "h4", "h5", "h6", "img",
]);

const DROP_TAGS = new Set([
  "script", "style", "iframe", "object", "embed", "link", "meta", "base",
  "form", "input", "button", "textarea", "select", "option", "svg", "math",
  "video", "audio", "source", "track", "canvas", "applet", "frame", "frameset",
]);

const TAG_ATTRS: Record<string, Set<string>> = {
  a: new Set(["href"]),
  img: new Set(["src", "alt", "width", "height"]),
  td: new Set(["colspan", "rowspan", "align"]),
  th: new Set(["colspan", "rowspan", "align"]),
  table: new Set(["border", "cellpadding", "cellspacing"]),
  ol: new Set(["start"]),
};

const CLASS_TAGS = new Set(["code", "pre"]);

const MAX_HTML_LENGTH = 4_000_000;

function isSafeUrl(value: string, allowImageData: boolean): boolean {
  const url = value.trim().replace(/[\u0000-\u001f\u007f]/g, "").toLowerCase();
  if (url.startsWith("http://") || url.startsWith("https://") || url.startsWith("mailto:")) {
    return true;
  }
  if (allowImageData && /^data:image\/(png|jpe?g|gif|webp);base64,/.test(url)) {
    return true;
  }
  return false;
}

function sanitizeElement(el: Element, images: boolean): void {
  const tag = el.tagName.toLowerCase();

  if (DROP_TAGS.has(tag)) {
    el.remove();
    return;
  }

  if (!ALLOWED_TAGS.has(tag) || (tag === "img" && !images)) {
    // Unknown / disallowed wrapper: keep its text content, drop the element.
    const parent = el.parentNode;
    if (!parent) return;
    const fragment = document.createDocumentFragment();
    while (el.firstChild) fragment.appendChild(el.firstChild);
    for (const child of Array.from(fragment.children)) {
      sanitizeElement(child, images);
    }
    parent.insertBefore(fragment, el);
    el.remove();
    return;
  }

  const allowed = TAG_ATTRS[tag] ?? new Set<string>();

  for (const attr of Array.from(el.attributes)) {
    const name = attr.name.toLowerCase();
    const value = attr.value;

    if (name.startsWith("on") || name === "style" || name === "srcdoc" ||
        name === "formaction" || name === "xlink:href" || name === "srcset") {
      el.removeAttribute(attr.name);
      continue;
    }

    if (name === "class") {
      if (!CLASS_TAGS.has(tag)) el.removeAttribute(attr.name);
      continue;
    }

    if (!allowed.has(name)) {
      el.removeAttribute(attr.name);
      continue;
    }

    if ((name === "href" || name === "src") && !isSafeUrl(value, tag === "img")) {
      el.removeAttribute(attr.name);
    }
  }

  if (tag === "a" && el.getAttribute("href")) {
    el.setAttribute("target", "_blank");
    el.setAttribute("rel", "noopener noreferrer");
  }

  sanitizeChildren(el, images);
}

function sanitizeChildren(parent: ParentNode, images: boolean): void {
  for (const child of Array.from(parent.children)) {
    sanitizeElement(child, images);
  }
}

export function sanitizeHtml(html: string, options: { images?: boolean } = {}): string {
  if (!html) return "";
  if (typeof document === "undefined") return "";

  const input = html.length > MAX_HTML_LENGTH ? html.slice(0, MAX_HTML_LENGTH) : html;
  const template = document.createElement("template");
  template.innerHTML = input;
  sanitizeChildren(template.content, options.images ?? false);
  return template.innerHTML;
}
