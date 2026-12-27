#!/usr/bin/env python3
"""Build reader.html: a single offline HTML file containing every tutorial
in this directory, with per-section comment boxes.

Why: reading on GitHub gives you no way to scribble questions in the
margins and hand them back. Open reader.html in any browser (file:// is
fine, no server, no account), click "comment" under any section, type.
Comments persist in browser local storage. "Export comments" downloads
them as Markdown with section anchors, ready to paste back to Muse.

Re-run this after editing a tutorial:  python3 build-reader.py
The Markdown files stay the source of truth; reader.html is generated.
"""
import argparse
import base64
import json
import sys
import re
from pathlib import Path

HERE = Path(__file__).resolve().parent

TEMPLATE = r"""<!DOCTYPE html>
<html lang="en"><head><meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>idtech3-wasm tutorials — reader</title>
<style>
 body{font:16px/1.55 Georgia,serif;max-width:46em;margin:2em auto;padding:0 1em;color:#1a1a1a;background:#fdfcf9}
 h1,h2,h3{font-family:Helvetica,Arial,sans-serif;line-height:1.25}
 h2{color:#8a3324;margin-top:1.6em} code{font:0.9em Menlo,Consolas,monospace;background:#f0ece2;padding:0 .25em}
 pre{background:#f4f1ec;padding:.8em;overflow-x:auto} pre code{background:none;padding:0}
 table{border-collapse:collapse;font:0.85em Helvetica,Arial,sans-serif}
 td,th{border:1px solid #c9c2b4;padding:.3em .6em;text-align:left}
 blockquote{border-left:3px solid #8a3324;margin-left:0;padding-left:1em;color:#444}
 #bar{position:sticky;top:0;background:#fdfcf9;border-bottom:1px solid #c9c2b4;padding:.5em 0;
      font:0.9em Helvetica,Arial,sans-serif;display:flex;gap:.6em;align-items:center;flex-wrap:wrap}
 button{font:inherit;cursor:pointer;border:1px solid #8a3324;background:#fff;color:#8a3324;
        border-radius:4px;padding:.25em .8em}
 button:hover{background:#8a3324;color:#fff}
 .cbtn{font-size:.75em;border-color:#c9c2b4;color:#777;padding:.1em .6em;margin:.2em 0 .8em}
 .cbtn.has{border-color:#8a3324;color:#8a3324;font-weight:bold}
 .cbox{display:none;margin:0 0 1.2em}
 .cbox.open{display:block}
 .cbox textarea{width:100%;min-height:5em;font:0.95em Georgia,serif;padding:.5em;box-sizing:border-box;
   border:1px solid #c9c2b4;border-radius:4px;background:#fffdf5}
 .docsep{border:none;border-top:2px solid #8a3324;margin:3em 0}
 @media (prefers-color-scheme:dark){
  body{background:#181713;color:#e8e4da} #bar{background:#181713}
  code,pre{background:#26241f} blockquote{color:#bbb}
  .cbox textarea{background:#201e19;color:#e8e4da} button{background:#201e19}}
</style></head><body>
<div id="bar">
 <strong>Tutorials</strong><span id="toc"></span>
 <span style="flex:1"></span><span id="count"></span>
 <button id="export">Export comments (.md)</button>
 <button id="copy">Copy comments</button>
</div>
<div id="docs"></div>
<script>
"use strict";
const DOCS = __DOCS__;
const KEY = "tutorial-comments-v1";
let comments = {};
try { comments = JSON.parse(localStorage.getItem(KEY) || "{}"); } catch (e) { comments = {}; }

const esc = s => s.replace(/&/g,"&amp;").replace(/</g,"&lt;").replace(/>/g,"&gt;");
function inline(s){
  return esc(s)
    .replace(/`([^`]+)`/g,"<code>$1</code>")
    .replace(/\*\*([^*]+)\*\*/g,"<strong>$1</strong>")
    .replace(/(^|[^*])\*([^*\n]+)\*/g,"$1<em>$2</em>")
    .replace(/!\[([^\]]*)\]\(([^)]+)\)/g,
             '<img alt="$1" src="$2" style="max-width:100%">')
    .replace(/\[([^\]]+)\]\(([^)]+)\)/g,'<a href="$2">$1</a>');
}
const slug = s => s.toLowerCase().replace(/[^a-z0-9]+/g,"-").replace(/^-|-$/g,"");

// Minimal Markdown subset: headings, paragraphs, lists, fences, tables,
// blockquotes, rules. Enough for these tutorials; not a general renderer.
function render(md){
  const lines = md.replace(/^---\n[\s\S]*?\n---\n/,"").split("\n");
  let html = "", i = 0, para = [], list = null;
  const flushPara = () => { if (para.length){ html += "<p>"+inline(para.join(" "))+"</p>"; para=[]; } };
  const flushList = () => { if (list){ html += "</"+list+">"; list=null; } };
  while (i < lines.length){
    const ln = lines[i];
    if (/^```/.test(ln)){ flushPara(); flushList(); let code=[];
      for (i++; i<lines.length && !/^```/.test(lines[i]); i++) code.push(lines[i]);
      i++; html += "<pre><code>"+esc(code.join("\n"))+"</code></pre>"; continue; }
    const h = ln.match(/^(#{1,4})\s+(.*)/);
    if (h){ flushPara(); flushList();
      const lvl=h[1].length, text=h[2].trim();
      html += `<h${lvl} id="${slug(text)}" data-section="${esc(text)}">${inline(text)}</h${lvl}>`;
      i++; continue; }
    if (/^\|/.test(ln) && i+1<lines.length && /^\|[\s:|-]+\|?$/.test(lines[i+1])){
      flushPara(); flushList();
      const row = r => r.replace(/^\||\|$/g,"").split("|").map(c=>c.trim());
      html += "<table><tr>"+row(ln).map(c=>"<th>"+inline(c)+"</th>").join("")+"</tr>";
      for (i+=2; i<lines.length && /^\|/.test(lines[i]); i++)
        html += "<tr>"+row(lines[i]).map(c=>"<td>"+inline(c)+"</td>").join("")+"</tr>";
      html += "</table>"; continue; }
    if (/^>\s?/.test(ln)){ flushPara(); flushList(); let q=[];
      while (i<lines.length && /^>\s?/.test(lines[i])) q.push(lines[i++].replace(/^>\s?/,""));
      html += "<blockquote>"+inline(q.join(" "))+"</blockquote>"; continue; }
    if (/^(-{3,}|\*{3,})$/.test(ln.trim())){ flushPara(); flushList(); html+="<hr>"; i++; continue; }
    const li = ln.match(/^\s*(?:[-*]|\d+\.)\s+(.*)/);
    if (li){ flushPara(); const kind=/^\s*\d/.test(ln)?"ol":"ul";
      if (list!==kind){ flushList(); html+="<"+kind+">"; list=kind; }
      html += "<li>"+inline(li[1])+"</li>"; i++; continue; }
    if (!ln.trim()){ flushPara(); flushList(); i++; continue; }
    para.push(ln.trim()); i++;
  }
  flushPara(); flushList();
  return html;
}

const docsEl = document.getElementById("docs");
let selBtn = null;
document.addEventListener("mouseup", () => {
  const sel = window.getSelection();
  const text = sel ? sel.toString().trim().replace(/\s+/g," ") : "";
  if (selBtn){ selBtn.remove(); selBtn = null; }
  if (text.length < 3 || !docsEl.contains(sel.anchorNode)) return;
  // Which doc/section is the selection in?
  let node = sel.anchorNode.nodeType === 1 ? sel.anchorNode : sel.anchorNode.parentElement;
  const section = node.closest("section");
  let heading = null, el = node;
  while (el && el !== section){
    let sib = el.previousElementSibling;
    while (sib){ if (/^H[23]$/.test(sib.tagName)){ heading = sib; break; } sib = sib.previousElementSibling; }
    if (heading) break;
    el = el.parentElement;
  }
  const docFile = section?.dataset.file || DOCS[0].file;
  const rect = sel.getRangeAt(0).getBoundingClientRect();
  selBtn = document.createElement("button");
  selBtn.textContent = "comment on selection";
  selBtn.style.cssText = "position:fixed;z-index:9;left:"+(rect.left)+"px;top:"+(rect.bottom+6)+"px";
  selBtn.onclick = () => {
    const id = "q" + Date.now();
    comments[id] = {doc: docFile, section: heading?.dataset.section || "(top)",
                    anchor: heading?.id || "", quote: text, text: "", order: Date.now()};
    localStorage.setItem(KEY, JSON.stringify(comments));
    selBtn.remove(); selBtn = null;
    renderQuotes(); updateCount();
    document.querySelector(`[data-qid="${id}"] textarea`)?.focus();
  };
  document.body.appendChild(selBtn);
});
const tocEl = document.getElementById("toc");
DOCS.forEach((doc, di) => {
  if (di) docsEl.insertAdjacentHTML("beforeend", '<hr class="docsep">');
  const wrap = document.createElement("section");
  wrap.dataset.file = doc.file;
  wrap.innerHTML = render(doc.md);
  docsEl.appendChild(wrap);
  const title = (doc.md.match(/^#\s+(.*)/m) || [,""])[1] || doc.file;
  tocEl.insertAdjacentHTML("beforeend",
    ` <a href="#${slug(title)}">${esc(doc.file)}</a>`);
  // A comment box under every h2/h3 section heading.
  wrap.querySelectorAll("h2,h3").forEach(h => {
    const id = doc.file + "#" + h.id;
    const btn = document.createElement("button");
    btn.className = "cbtn"; btn.textContent = "comment";
    const box = document.createElement("div"); box.className = "cbox";
    const ta = document.createElement("textarea");
    ta.placeholder = "Questions or comments on: " + h.dataset.section;
    ta.value = comments[id]?.text || "";
    box.appendChild(ta);
    h.after(box); h.after(btn);
    const refresh = () => {
      const has = !!(comments[id]?.text || "").trim();
      btn.classList.toggle("has", has);
      btn.textContent = has ? "comment ●" : "comment";
      updateCount();
    };
    btn.onclick = () => { box.classList.toggle("open"); if (box.classList.contains("open")) ta.focus(); };
    ta.oninput = () => {
      comments[id] = {doc: doc.file, section: h.dataset.section, anchor: h.id,
                      quote: h.dataset.section, text: ta.value, order: comments[id]?.order || 0};
      if (!ta.value.trim()) delete comments[id];
      localStorage.setItem(KEY, JSON.stringify(comments));
      refresh();
    };
    refresh();
  });
});

function renderQuotes(){
  let panel = document.getElementById("quotes");
  if (!panel){
    panel = document.createElement("div"); panel.id = "quotes";
    docsEl.before(panel);
  }
  const qs = Object.entries(comments).filter(([,c]) => c.quote && c.order > 0);
  panel.innerHTML = qs.length ? "<h2>Your quoted passages</h2>" : "";
  for (const [id,c] of qs){
    const div = document.createElement("div"); div.dataset.qid = id;
    div.innerHTML = "<blockquote>" + esc(c.quote) + "</blockquote>" +
      "<p style='font:.85em Helvetica,sans-serif;color:#777'>" + esc(c.doc) +
      " — " + esc(c.section) + "</p>";
    const box = document.createElement("div"); box.className = "cbox open";
    const ta = document.createElement("textarea");
    ta.placeholder = "Your question about this passage…"; ta.value = c.text || "";
    ta.oninput = () => { comments[id].text = ta.value;
      localStorage.setItem(KEY, JSON.stringify(comments)); updateCount(); };
    const del = document.createElement("button"); del.className = "cbtn"; del.textContent = "delete";
    del.onclick = () => { delete comments[id];
      localStorage.setItem(KEY, JSON.stringify(comments)); renderQuotes(); updateCount(); };
    box.appendChild(ta); div.appendChild(box); div.appendChild(del);
    panel.appendChild(div);
  }
}
function updateCount(){
  const n = Object.values(comments).filter(c => c.text.trim()).length;
  document.getElementById("count").textContent =
    n ? n + " comment" + (n>1?"s":"") : "no comments yet";
}
function exportMd(){
  // Document order: by tutorial, then section position is approximated by
  // creation order for quotes and heading order is preserved in the file;
  // entries with a quote export as quote-then-question pairs, mirroring
  // pasting a line into chat and asking about it.
  const items = Object.values(comments).filter(c => c.text.trim());
  let out = "# Tutorial comments\n\nExported " + new Date().toISOString().slice(0,10) +
            " from docs/tutorials/reader.html\n";
  for (const doc of DOCS){
    const mine = items.filter(c => c.doc === doc.file)
                      .sort((a,b) => (a.order||0) - (b.order||0));
    if (!mine.length) continue;
    out += "\n## " + doc.file + "\n";
    for (const c of mine){
      out += "\n> " + (c.quote || c.section).replace(/\n/g, "\n> ") + "\n";
      out += "> — " + c.section + (c.anchor ? " (#" + c.anchor + ")" : "") + "\n\n";
      out += c.text.trim() + "\n";
    }
  }
  return out;
}
document.getElementById("export").onclick = () => {
  const blob = new Blob([exportMd()], {type:"text/markdown"});
  const a = document.createElement("a");
  a.href = URL.createObjectURL(blob); a.download = "tutorial-comments.md"; a.click();
  URL.revokeObjectURL(a.href);
};
document.getElementById("copy").onclick = async e => {
  await navigator.clipboard.writeText(exportMd());
  e.target.textContent = "Copied"; setTimeout(()=>e.target.textContent="Copy comments",1500);
};
renderQuotes();
updateCount();
</script></body></html>
"""


def inline_images(md: str, here: Path) -> str:
    # Screenshots live in docs/images/ (the asset guard's one exception);
    # embed them as data URIs so reader.html stays a single offline file.
    def repl(m: re.Match) -> str:
        target = (here / m.group(2)).resolve()
        if target.suffix.lower() not in (".jpg", ".jpeg", ".png") or not target.exists():
            return m.group(0)
        mime = "image/png" if target.suffix.lower() == ".png" else "image/jpeg"
        data = base64.b64encode(target.read_bytes()).decode()
        return f"![{m.group(1)}](data:{mime};base64,{data})"
    return re.sub(r"!\[([^\]]*)\]\(([^)]+)\)", repl, md)


def render(here: Path) -> str:
    docs = [
        {"file": p.name, "md": inline_images(p.read_text(), here)}
        for p in sorted(here.glob("[0-9]*.md"))
    ]
    if not docs:
        raise SystemExit("no tutorial .md files found")
    return TEMPLATE.replace("__DOCS__", json.dumps(docs))


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--check", action="store_true",
                    help="fail if reader.html is stale, write nothing")
    ap.add_argument("--root", type=Path, default=HERE.parent.parent,
                    help="repo tree to judge (sanity: the candidate)")
    args = ap.parse_args()
    here = args.root.resolve() / "docs" / "tutorials"
    html = render(here)
    out = here / "reader.html"
    if args.check:
        if not out.exists() or out.read_text() != html:
            print("docs/tutorials/reader.html is stale; run "
                  "python3 docs/tutorials/build-reader.py",
                  file=sys.stderr)
            return 1
        print("docs/tutorials/reader.html current")
        return 0
    out.write_text(html)
    print(f"wrote {out} ({len(html)} bytes)")
    return 0


if __name__ == "__main__":
    sys.exit(main())
