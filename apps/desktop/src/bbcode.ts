// Renders a Nexus mod description (BBCode with <br /> line breaks) to safe
// HTML: everything is escaped first, then a known set of tags is turned back
// into markup. Links and images must be http(s).
import { esc } from "./dom";

const SAFE_URL = /^https?:\/\/[^\s"'<>]+$/i;

function url(raw: string): string | null {
  const u = raw.trim().replace(/&amp;/g, "&").replace(/^&quot;|&quot;$/g, "").replace(/^["']|["']$/g, "");
  return SAFE_URL.test(u) ? esc(u) : null;
}

const SIZES: Record<string, string> = { "1": "small", "2": "small", "4": "big", "5": "big", "6": "big", "7": "big" };

export function bbcode(src: string): string {
  let s = esc(src.replace(/\r/g, ""));
  s = s.replace(/&lt;br\s*\/?&gt;\n?/gi, "\n");
  // Code blocks keep their content verbatim.
  const blocks: string[] = [];
  s = s.replace(/\[code\]([\s\S]*?)\[\/code\]/gi, (_, c: string) => { blocks.push(`<pre>${c.replace(/^\n+|\n+$/g, "")}</pre>`); return `\u0000${blocks.length - 1}\u0000`; });
  const simple: [RegExp, string][] = [
    [/\[b\]([\s\S]*?)\[\/b\]/gi, "<b>$1</b>"],
    [/\[i\]([\s\S]*?)\[\/i\]/gi, "<i>$1</i>"],
    [/\[u\]([\s\S]*?)\[\/u\]/gi, "<u>$1</u>"],
    [/\[s\]([\s\S]*?)\[\/s\]/gi, "<s>$1</s>"],
    [/\[center\]\n?([\s\S]*?)\[\/center\]\n?/gi, '<div class="center">$1</div>'],
    [/\[right\]([\s\S]*?)\[\/right\]/gi, '<div style="text-align:right">$1</div>'],
    [/\[heading\]([\s\S]*?)\[\/heading\]\n?/gi, "<h3>$1</h3>"],
    [/\[quote(?:=[^\]]*)?\]\n?([\s\S]*?)\[\/quote\]\n?/gi, "<blockquote>$1</blockquote>"],
    [/\[spoiler\]\n?([\s\S]*?)\[\/spoiler\]\n?/gi, "<details><summary>Spoiler</summary>$1</details>"],
    [/\[line\]\n?/gi, "<hr>"],
    [/\[hr\]\n?/gi, "<hr>"],
  ];
  // Nested tags of the same kind: apply repeatedly until stable.
  for (let pass = 0; pass < 4; pass++) {
    const before = s;
    for (const [re, rep] of simple) s = s.replace(re, rep);
    s = s.replace(/\[size=&quot;?(\d)&quot;?\]([\s\S]*?)\[\/size\]/gi, (_, n: string, t: string) => SIZES[n] ? `<span class="${SIZES[n]}">${t}</span>` : t);
    // Author colors are picked for Nexus' own themes; keep the text only.
    s = s.replace(/\[(color|font|style)=[^\]]*\]([\s\S]*?)\[\/\1\]/gi, "$2");
    if (s === before) break;
  }
  s = s.replace(/\[img(?:=[^\]]*)?\]\s*([\s\S]*?)\s*\[\/img\]/gi, (_, u: string) => { const v = url(u); return v ? `<img src="${v}" loading="lazy" alt="">` : ""; });
  s = s.replace(/\[url=([^\]]+)\]([\s\S]*?)\[\/url\]/gi, (_, u: string, t: string) => { const v = url(u); return v ? `<a href="${v}" data-external>${t}</a>` : t; });
  s = s.replace(/\[url\]([\s\S]*?)\[\/url\]/gi, (_, u: string) => { const v = url(u); return v ? `<a href="${v}" data-external>${v}</a>` : u; });
  s = s.replace(/\[youtube\]([\w-]+)\[\/youtube\]/gi, '<a href="https://www.youtube.com/watch?v=$1" data-external>YouTube video</a>');
  s = s.replace(/\[list(=1)?\]\n?([\s\S]*?)\[\/list\]\n?/gi, (_, ordered: string | undefined, body: string) => {
    const items = body.split(/\[\*\]/).map((x) => x.replace(/\[\/\*\]/g, "").trim()).filter(Boolean);
    const tag = ordered ? "ol" : "ul";
    return `<${tag}>${items.map((x) => `<li>${x}</li>`).join("")}</${tag}>`;
  });
  s = s.replace(/[\u200B\uFEFF]/g, "");
  s = s.replace(/\n{3,}/g, "\n\n").replace(/\n/g, "<br>");
  s = s.replace(/(<\/(?:h3|blockquote|ul|ol|pre|div|details)>|<hr>)(?:<br>)+/g, "$1");
  return s.replace(/\u0000(\d+)\u0000/g, (_, i: string) => blocks[Number(i)]);
}
