"""Token usage and imputed cost of one agent run.

Both CLIs print one JSON object with --output-format json:

  claude  {"result": text, "total_cost_usd": x, "duration_ms": n,
           "usage": {"input_tokens", "output_tokens",
                     "cache_read_input_tokens",
                     "cache_creation_input_tokens"},
           "modelUsage": {model: {...}}, ...}
  agy     {"response": text, "status": s, "duration_seconds": x,
           "num_turns": n, "conversation_id": s,
           "usage": {"input_tokens", "output_tokens", "thinking_tokens",
                     "cache_read_tokens", "total_tokens"}}
          (agy 1.6.1; no cost field)

Nothing here may fail an attempt: whatever is missing or malformed
becomes None, and the object is kept raw (minus the answer text).

Normalized tokens, so that cost is a plain sum of tokens x price:
input = uncached input only, output = including thinking.

Costs are imputed API-equivalent values. The agents run on subscription
plans, so nothing here is an amount billed.
"""
import json
import math
import re
import shlex

TOKEN_FIELDS = ("input_tokens", "output_tokens", "cache_read_tokens",
                "cache_write_tokens")
PRICE_OF = dict(zip(TOKEN_FIELDS,
                    ("input", "output", "cache_read", "cache_write")))
EFFORT_SUFFIX = re.compile(r"-(none|low|medium|high|xhigh|max)$")
COST_NOTE = ("imputed API-equivalent, not billed (subscription plans)")
SOURCE_LABEL = {"provider": "reported by CLI",
                "estimated": "ESTIMATED from price table",
                "estimated-placeholder":
                    "ESTIMATED from PLACEHOLDER prices, TODO verify"}


def _number(v):
    if isinstance(v, bool) or not isinstance(v, (int, float)):
        return None
    return v if 0 <= v < 2**53 and math.isfinite(v) else None


def _tokens(usage, key):
    v = _number(usage.get(key))
    return None if v is None else int(v)


def _loads(text):
    try:
        return json.loads(text)
    except (ValueError, RecursionError):
        return None


def _envelope(stdout):
    """The result object, tolerating log lines around it."""
    fallback = None
    for text in (stdout, *reversed(stdout.splitlines())):
        if not text.lstrip().startswith(("{", "[")):
            continue
        doc = _loads(text)
        if isinstance(doc, list):  # claude --verbose: list of messages
            res = next((m for m in reversed(doc) if isinstance(m, dict)
                        and m.get("type") == "result"), None)
            if res is None:
                res = next((m for m in reversed(doc) if isinstance(m, dict)
                            and ({"session_id", "conversation_id"}
                                 & m.keys())), None)
            doc = res
        if isinstance(doc, dict):
            if {"result", "response", "usage"} & doc.keys():
                return doc
            if fallback is None and (
                    {"session_id", "conversation_id"} & doc.keys()):
                fallback = doc
    for m in re.finditer(r"^\{", stdout, re.M):  # pretty-printed in noise
        try:
            doc, _ = json.JSONDecoder().raw_decode(stdout, m.start())
        except (ValueError, RecursionError):
            continue
        if isinstance(doc, dict):
            if {"result", "response", "usage"} & doc.keys():
                return doc
            if fallback is None and (
                    {"session_id", "conversation_id"} & doc.keys()):
                fallback = doc
    return fallback


def extract_session_id(harness: str | None, doc) -> str | None:
    """Extract session/conversation ID from a parsed CLI JSON object."""
    if not isinstance(doc, dict):
        return None
    if harness == "claude":
        keys = ("session_id",)
    elif harness == "agy":
        keys = ("conversation_id",)
    else:
        keys = ("session_id", "conversation_id")
    for key in keys:
        val = doc.get(key)
        if isinstance(val, str) and val.strip():
            return val.strip()
    return None


def resume_command(harness: str | None, session_id: str | None) -> str | None:
    """Exact CLI command to resume a harness session, or None."""
    if not isinstance(session_id, str) or not session_id.strip():
        return None
    sid = shlex.quote(session_id.strip())
    if harness == "claude":
        return f"claude --resume {sid}"
    if harness == "agy":
        return f"agy --conversation {sid}"
    return None


def _claude_tokens(u):
    return {"input_tokens": _tokens(u, "input_tokens"),
            "output_tokens": _tokens(u, "output_tokens"),
            "cache_read_tokens": _tokens(u, "cache_read_input_tokens"),
            "cache_write_tokens": _tokens(u, "cache_creation_input_tokens")}


def _agy_tokens(u):
    inp, out = _tokens(u, "input_tokens"), _tokens(u, "output_tokens")
    cache = _tokens(u, "cache_read_tokens")
    think, total = _tokens(u, "thinking_tokens"), _tokens(u, "total_tokens")
    # agy does not document whether input includes cached tokens or output
    # includes thinking. total_tokens tells; otherwise assume the Gemini
    # API convention (cached inside input, thinking on top of output).
    cache_inside, think_extra = True, True
    for ci, te in ((True, True), (True, False), (False, True),
                   (False, False)):
        if total == ((inp or 0) + (out or 0) + (0 if ci else cache or 0)
                     + (think or 0 if te else 0)):
            cache_inside, think_extra = ci, te
            break
    if inp is not None and cache_inside:
        inp = max(0, inp - (cache or 0))
    if think_extra and think is not None:
        out = (out or 0) + think
    return {"input_tokens": inp, "output_tokens": out,
            "cache_read_tokens": cache,
            "cache_write_tokens": _tokens(u, "cache_write_tokens")}


def parse(harness: str, stdout: str) -> dict:
    """-> {text, raw, cost_usd, session_id, <TOKEN_FIELDS>}, each None if absent."""
    out = dict.fromkeys(("text", "raw", "cost_usd", "session_id", *TOKEN_FIELDS))
    doc = _envelope(stdout or "")
    if doc is None:
        return out
    text_key = "response" if harness == "agy" else "result"
    if isinstance(doc.get(text_key), str):
        out["text"] = doc[text_key]
        doc = {k: v for k, v in doc.items() if k != text_key}
    out["raw"] = doc
    out["session_id"] = extract_session_id(harness, doc)
    out["cost_usd"] = _number(doc.get("total_cost_usd"))
    u = doc.get("usage")
    if isinstance(u, dict):
        out.update((_agy_tokens if harness == "agy" else _claude_tokens)(u))
    return out


def estimate(tokens: dict, model, prices: dict):
    """tokens x price table -> (usd, source), (None, None) if unknown.

    Looks up the exact model, then the model without its effort suffix.
    """
    table = (prices or {}).get("models", {})
    price = table.get(model) or table.get(
        EFFORT_SUFFIX.sub("", model or ""))
    if not price or (tokens.get("input_tokens") is None
                     or tokens.get("output_tokens") is None):
        return None, None
    usd = 0.0
    for field, key in PRICE_OF.items():
        n = tokens.get(field) or 0
        if n and _number(price.get(key)) is None:
            return None, None
        usd += n * (price.get(key) or 0) / 1e6
    return usd, ("estimated-placeholder" if price.get("placeholder")
                 else "estimated")


def attempt_fields(parsed: dict, model, prices: dict) -> dict:
    """Parsed usage -> columns of the attempts table."""
    cost, source = parsed["cost_usd"], "provider"
    if cost is None:
        cost, source = estimate(parsed, model, prices)
    raw = parsed["raw"]
    return {**{k: parsed[k] for k in TOKEN_FIELDS},
            "usage_json": None if raw is None else json.dumps(raw),
            "cost_usd": cost, "cost_source": source,
            "session_id": parsed.get("session_id")}


# -- display -------------------------------------------------------------
def describe_model(row) -> str:
    if not row["harness"]:
        return "model not recorded"
    if not row["model"]:
        return f"{row['harness']}, no model"
    return (f"{row['harness']}/{row['provider'] or '?'}/{row['model']} "
            f"effort={row['effort'] or '?'}")


def describe_cost(row) -> str:
    if row["cost_usd"] is None:
        return "cost unknown"
    label = SOURCE_LABEL.get(row["cost_source"], row["cost_source"])
    return f"${row['cost_usd']:.4f} ({label})"


def describe_tokens(row) -> str:
    if all(row[k] is None for k in TOKEN_FIELDS):
        return "tokens unknown"
    show = lambda k: "?" if row[k] is None else f"{row[k]:,}"
    return (f"in {show('input_tokens')}, "
            f"cache read {show('cache_read_tokens')}, "
            f"cache write {show('cache_write_tokens')}, "
            f"out {show('output_tokens')}")


def rollup_lines(rows) -> list:
    """rows: DB.cost_rollup(), one per harness + model + cost source."""
    lines = [f"cost, {COST_NOTE}:"]
    models = {}
    for r in rows:
        models.setdefault((r["harness"], r["provider"], r["model"]),
                          []).append(r)

    def total(rs):
        n = sum(r["attempts"] for r in rs)
        costed = [r for r in rs if r["cost_usd"] is not None]
        parts = [f"${r_sum:.4f} {SOURCE_LABEL.get(src, src)}"
                 for src, r_sum in _by_source(costed).items()]
        return (f"${sum(r['cost_usd'] for r in costed):.4f}"
                f"{' = ' + ' + '.join(parts) if parts else ''}"
                f"; cost known for {sum(r['attempts'] for r in costed)}"
                f"/{n} attempts; agent time "
                f"{sum(r['agent_duration_s'] or 0 for r in rs):.0f}s; "
                + describe_tokens({k: _sum(r[k] for r in rs)
                                   for k in TOKEN_FIELDS}))

    for (harness, provider, model), rs in models.items():
        lines.append(f"  {harness}/{provider or '?'}/{model}: {total(rs)}")
    lines.append(f"  project total: {total(rows)}" if rows else
                 "  project total: no attempts with a recorded model yet")
    return lines


def _by_source(rows):
    out = {}
    for r in rows:
        out[r["cost_source"]] = out.get(r["cost_source"], 0) + r["cost_usd"]
    return out


def _sum(values):
    known = [v for v in values if v is not None]
    return sum(known) if known else None
