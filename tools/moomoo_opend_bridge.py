#!/usr/bin/env python3
"""
Read-only moomoo OpenD -> MacDock desktop Stocks widget bridge.

Usage:
  1. Install official moomoo OpenD and sign in locally (default 127.0.0.1:11111).
  2. pip install moomoo-api
  3. python tools/moomoo_opend_bridge.py

Reads symbols from %APPDATA%\\MacDock-Preview-V2\\stocks.txt and writes live quotes
to %APPDATA%\\MacDock-Preview-V2\\moomoo_quotes.json (read-only; never places orders
and never stores account credentials).
"""

import json
import os
import sys
import time
from datetime import datetime
from pathlib import Path

try:
    from moomoo import OpenQuoteContext, RET_OK, SubType
except ImportError:
    print("Missing dependency: run `pip install moomoo-api` first.", file=sys.stderr)
    sys.exit(1)

APPDATA = Path(os.environ.get("APPDATA", ""))
CFG_DIR = APPDATA / "MacDock-Preview-V2"
STOCKS_TXT = CFG_DIR / "stocks.txt"
OUT_JSON = CFG_DIR / "moomoo_quotes.json"
HOST = os.environ.get("MOOMOO_OPEND_HOST", "127.0.0.1")
PORT = int(os.environ.get("MOOMOO_OPEND_PORT", "11111"))
POLL_SECS = max(3, int(os.environ.get("MOOMOO_POLL_SECS", "5")))


def to_moomoo_code(raw: str):
    s = raw.strip().upper()
    if not s or s.startswith("#") or s.startswith("//"):
        return None
    if s in ("^N225", "N225", "JP.N225", "NIKKEI"):
        return "JP.N225"
    if s.startswith(("JP.", "US.", "HK.")):
        return s
    if s.endswith(".T"):
        return "JP." + s[:-2]
    if s.endswith(".HK"):
        num = s[:-3].lstrip("0").zfill(5)
        return "HK." + num
    if len(s) == 4 and s.isdigit():
        return "JP." + s
    if s.startswith("^") or "=X" in s:
        return None
    return "US." + s


def load_symbols():
    if not STOCKS_TXT.exists():
        return [("JP.7203", "丰田汽车"), ("JP.9984", "软银集团"), ("US.NVDA", "英伟达")]
    out = []
    seen = set()
    for line in STOCKS_TXT.read_text(encoding="utf-8-sig").splitlines():
        line = line.strip()
        if not line or line.startswith(("#", "//")):
            continue
        parts = [p.strip() for p in line.replace("，", ",").split(",", 1)]
        code = to_moomoo_code(parts[0])
        alias = parts[1] if len(parts) > 1 else ""
        if code and code not in seen:
            seen.add(code)
            out.append((code, alias))
    return out[:12]


def main():
    CFG_DIR.mkdir(parents=True, exist_ok=True)
    ctx = OpenQuoteContext(host=HOST, port=PORT)
    subscribed = set()
    print(f"Connected to moomoo OpenD {HOST}:{PORT}; writing {OUT_JSON}")
    try:
        while True:
            pairs = load_symbols()
            codes = [c for c, _ in pairs]
            aliases = {c: a for c, a in pairs}
            new_codes = [c for c in codes if c not in subscribed]
            if new_codes:
                ret, err = ctx.subscribe(new_codes, [SubType.QUOTE], subscribe_push=False)
                if ret == RET_OK:
                    subscribed.update(new_codes)
                else:
                    print(f"subscribe warning: {err}", file=sys.stderr)
            if codes:
                ret, df = ctx.get_stock_quote(codes)
                if ret == RET_OK and df is not None and len(df) > 0:
                    quotes = []
                    for _, row in df.iterrows():
                        code = str(row["code"])
                        price = float(row["last_price"])
                        prev = float(row["prev_close_price"]) if row["prev_close_price"] else None
                        pct = ((price - prev) / prev * 100.0) if (prev and prev > 0) else None
                        quotes.append({
                            "symbol": code,
                            "name": aliases.get(code) or str(row.get("name", "")),
                            "currency": "JPY" if code.startswith("JP.") else ("HKD" if code.startswith("HK.") else "USD"),
                            "price": price,
                            "prev_close": prev,
                            "change_pct": pct,
                        })
                    payload = {
                        "updated_hhmm": datetime.now().strftime("%H:%M"),
                        "quotes": quotes,
                    }
                    tmp = OUT_JSON.with_suffix(".tmp")
                    tmp.write_text(json.dumps(payload, ensure_ascii=False), encoding="utf-8")
                    tmp.replace(OUT_JSON)
            time.sleep(POLL_SECS)
    finally:
        ctx.close()


if __name__ == "__main__":
    main()
