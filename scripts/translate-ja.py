#!/usr/bin/env python3
"""Translates English documents to their Japanese versions with Gemini, from the English alone.

    scripts/translate-ja.py README.md docs/snapshots.md ...

Each document is written to its Japanese path (README.md -> README.ja.md, docs/X.md -> docs/ja/X.md), with the terms
of scripts/ja-terms.tsv. The existing Japanese is not given to the model, so a translation does not drift from the
English. Read the diff and adjust it before committing: anchors into other documents, and output of the tool shown in
examples, need a look. The key is GEMINI_API_KEY (or a proxy that adds it); the model is PAWTRAIL_JA_MODEL.
"""
import json, os, sys, time, urllib.request
from concurrent.futures import ThreadPoolExecutor

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
MODEL = os.environ.get("PAWTRAIL_JA_MODEL", "gemini-4-hydrogen")
PRICE = (1.5e-6, 7.5e-6)  # USD per input and output token (thinking included) for gemini-4-hydrogen


def ja_path(en):
    if en == "README.md":
        return "README.ja.md"
    d, f = os.path.split(en)
    if d != "docs":
        sys.exit(f"{en}: only README.md and docs/*.md have a Japanese version")
    return f"docs/ja/{f}"


def read(p):
    with open(os.path.join(ROOT, p), encoding="utf-8") as f:
        return f.read()


def terms():
    rows = [l.split("\t") for l in read("scripts/ja-terms.tsv").splitlines() if l.strip() and not l.startswith("#")]
    return "\n".join(f"  - {en} = {ja}" for en, ja in rows)


def prompt(en, ja):
    switch = f"[English](../{os.path.basename(en)}) | 日本語" if ja.startswith("docs/ja/") else "[English](README.md) | 日本語"
    return f"""あなたは技術文書の翻訳者です。英語の文書 {en} を、自然で正確な日本語に訳してください。訳は {ja} になります。

守ること:
- 意味は英語版と同じに保つ。情報を足したり削ったりしない。
- Markdown の構造(見出しの階層、表、箇条書き、コードブロック)はそのまま。見出しも訳す。
- 言語切り替えの行は `{switch}` とする。
- `バッククォート` で囲まれた部分は、バッククォートごと一字も変えない(見出しの中でも)。コマンド、ファイル名、識別子、URL も変えない。
- コードブロックの中は、コメント(// や # の後)と、Mermaid の図のラベル(引用符の中の説明の英語)だけを訳し、ほかは一字も変えない。
- リンクの行き先: 英語の文書への行き先は日本語版に置き換える(README.md → README.ja.md、docs/X.md → docs/ja/X.md、images/pawtrail.svg → images/pawtrail.ja.svg)。相対パスは {ja} から見たものに直す。ほかの行き先は、{ja} から見た相対パスに直すだけにする。見出しへのアンカー(#…)は、訳した見出しに合わせる。
- 文体は「です・ます」。表の説明欄も文にする。
- 題や見出しを「X と、その Y」「X とその Y」の形にしない(英語が "X, and Y" でも)。
- 表記: 括弧は半角の ( ) で、前後に空白を入れない(例: `manifest.json`(`report.json` にも…))。名詞を並べるときは「・」で区切り、節をつなぐときは「、」。英数字と日本語の間には半角空白を入れる。
- 用語は次の対応表に従う(ツールの日本語の出力とほかの日本語文書に合わせるため):
{terms()}
- 背景の文書は、用語の意味を確かめるためだけに使い、訳す対象にはしない。
- 出力は訳した {ja} の全文だけ。前置きや説明、``` で全体を囲むことはしない。"""


def translate(en):
    ja = ja_path(en)
    parts = [] if en == "README.md" else [{"text": "## 背景: README.md(英語)\n\n" + read("README.md")}]
    parts.append({"text": f"## 訳す文書: {en}\n\n" + read(en)})
    body = {"systemInstruction": {"parts": [{"text": prompt(en, ja)}]}, "contents": [{"role": "user", "parts": parts}],
            "generationConfig": {"temperature": 0.2, "maxOutputTokens": 65536}}
    headers = {"Content-Type": "application/json"}
    if os.environ.get("GEMINI_API_KEY"):
        headers["x-goog-api-key"] = os.environ["GEMINI_API_KEY"]
    url = f"https://generativelanguage.googleapis.com/v1beta/models/{MODEL}:generateContent"
    start = time.time()
    r = json.load(urllib.request.urlopen(urllib.request.Request(url, json.dumps(body).encode(), headers), timeout=900))
    c = r["candidates"][0]
    if c.get("finishReason") != "STOP":
        return f"{ja}: not written ({c.get('finishReason')})", 0
    text = "".join(p.get("text", "") for p in c["content"]["parts"] if not p.get("thought")).rstrip("\n") + "\n"
    with open(os.path.join(ROOT, ja), "w", encoding="utf-8") as f:
        f.write(text)
    u = r.get("usageMetadata", {})
    i, o = u.get("promptTokenCount", 0), u.get("candidatesTokenCount", 0) + u.get("thoughtsTokenCount", 0)
    usd = i * PRICE[0] + o * PRICE[1]
    return f"{ja}: {round(time.time() - start)} s, {i} tokens in, {o} out, about ${usd:.3f}", usd


if __name__ == "__main__":
    if len(sys.argv) < 2:
        sys.exit(__doc__)
    with ThreadPoolExecutor(4) as pool:
        results = list(pool.map(translate, sys.argv[1:]))
    for line, _ in results:
        print(line)
    print(f"about ${sum(u for _, u in results):.3f} in all ({MODEL})")
