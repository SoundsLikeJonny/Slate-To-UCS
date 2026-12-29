"""A stand-in for `ttucs serve`, so the desktop UI can be driven in a browser.

`apps/desktop/src/main.tsx` builds an `EngineClient` from the `endpoint` and `token` query
parameters whenever the page is not inside Tauri, so a plain browser tab on the Vite dev
server exercises the real components against a real HTTP server. This module supplies that
server when no `ttucs` install is available.

It answers the routes `apps/desktop/src/lib/engine.ts` calls, with the envelopes
`packages/contract/openapi.yaml` declares, so every zod schema in `schema.ts` parses. It is
deterministic: the same description always yields the same prediction.

Two deliberate differences from the real engine, both required by the browser:

- it sends `access-control-allow-*` and answers `OPTIONS`, because the engine sends no CORS
  headers by design and a page on another origin is blocked before the request leaves;
- `/transcribe` sleeps for `--transcribe-delay` seconds so a cancel can be clicked mid-run.

Usage: `python3 tools/ui_harness/engine.py --port 8799 --token stub-token`.
"""

from __future__ import annotations

import argparse
import json
import sys
import time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from urllib.parse import parse_qs, urlparse

TAXONOMY = [
    ("DOORCreak", "DOORS", "Creaks", "Door Creak", "A door creaking as it moves."),
    ("DOORWood", "DOORS", "Wood", "Wooden Door", "A wooden door handling."),
    ("WINDHowl", "WIND", "Howl", "Wind Howl", "Wind howling through a gap."),
    ("FOOTStep", "FOOTSTEPS", "Concrete", "Footstep", "Footsteps on a hard surface."),
    ("RAINAmp", "RAIN", "Ambience", "Rain Ambience", "Steady rain falling."),
]
BY_ID = {row[0]: row for row in TAXONOMY}

FIXTURE_ROOT = "/fixtures/slates"
FIXTURE_FILES = [
    "door_creak_slow_take03.wav",
    "wind_howl_gap_take01.wav",
    "footsteps_concrete_take02.wav",
]

TRANSCRIBE_DELAY = 0.0
TOKEN = "stub-token"


def entry(row):
    """One taxonomy row in the shape `/taxonomy/*` returns."""
    cat_id, category, subcategory, cat_short, explanation = row
    return {
        "cat_id": cat_id,
        "category": category,
        "subcategory": subcategory,
        "cat_short": cat_short,
        "explanation": explanation,
    }


def pick(description):
    """The taxonomy row a description maps to, by keyword then by fallback."""
    lowered = description.lower()
    for cat_id, row in BY_ID.items():
        if row[3].split()[0].lower() in lowered:
            return row
    if "door" in lowered:
        return BY_ID["DOORCreak"]
    if "wind" in lowered:
        return BY_ID["WINDHowl"]
    if "foot" in lowered or "step" in lowered:
        return BY_ID["FOOTStep"]
    if "rain" in lowered:
        return BY_ID["RAINAmp"]
    return BY_ID["DOORWood"]


def slate(text):
    """The slate fields `/parse` returns for one description."""
    return {
        "raw_text": text,
        "description": text,
        "project": "ThickAsThieves",
        "location": "Stage 4",
        "microphones": ["MKH416"],
        "mic_types": ["shotgun"],
        "mic_setup": ["mono"],
        "recorder": "MixPre-6",
        "sample_rate": 96000,
        "bit_depth": "24",
        "take": "03",
        "scene": "12",
        "slate": "A",
        "perspective": ["exterior"],
        "date": "2026-12-28",
        "creator": "JON",
        "notes": None,
        "unparsed": [],
    }


def prediction(text, index):
    """One prediction, cycling the decision so all three badges can be seen."""
    row = pick(text)
    cat_id, category, subcategory, cat_short, _ = row
    confident = index % 3 != 2
    decision = "confident" if confident else "category_fallback"
    confidence = 0.91 if confident else 0.44
    alternatives = [
        {
            "cat_id": other[0],
            "category": other[1],
            "subcategory": other[2],
            "cat_short": other[3],
            "confidence": round(max(0.02, 0.06 - position * 0.01), 3),
        }
        for position, other in enumerate([r for r in TAXONOMY if r[0] != cat_id][:3])
    ]
    return {
        "text": text,
        "description": text,
        "cat_id": cat_id,
        "category": category,
        "subcategory": subcategory,
        "cat_short": cat_short,
        "category_full": f"{category}/{subcategory}",
        "confidence": confidence,
        "category_confidence": 0.88,
        "decision": decision,
        "alternatives": alternatives,
        "categories": [
            {"category": category, "confidence": 0.88},
            {"category": "FOLEY", "confidence": 0.07},
        ],
        "fx_name": cat_short,
        "keywords": [word for word in text.lower().split() if len(word) > 3][:4],
        "filename": f"{cat_id}_{cat_short}_JON_ThickAsThieves",
        "is_unknown": decision == "unknown",
        "slate": slate(text),
    }


class Handler(BaseHTTPRequestHandler):
    """The routes the desktop client calls, plus the CORS a browser needs."""

    protocol_version = "HTTP/1.1"

    def log_message(self, fmt, *args):
        sys.stderr.write("%s %s\n" % (self.command, self.path))

    def reply(self, payload, status=200):
        body = json.dumps(payload).encode()
        self.send_response(status)
        self.send_header("content-type", "application/json")
        self.send_header("content-length", str(len(body)))
        self.send_header("access-control-allow-origin", "*")
        self.send_header("access-control-allow-headers", "content-type, x-ttucs-token, accept")
        self.send_header("access-control-allow-methods", "GET, POST, OPTIONS")
        self.end_headers()
        self.wfile.write(body)

    def do_OPTIONS(self):
        self.send_response(204)
        self.send_header("access-control-allow-origin", "*")
        self.send_header("access-control-allow-headers", "content-type, x-ttucs-token, accept")
        self.send_header("access-control-allow-methods", "GET, POST, OPTIONS")
        self.send_header("content-length", "0")
        self.end_headers()

    def authorised(self):
        if self.path.split("?")[0] == "/health":
            return True
        if self.headers.get("x-ttucs-token") == TOKEN:
            return True
        self.reply({"error": "unauthorised"}, 401)
        return False

    def body(self):
        length = int(self.headers.get("content-length") or 0)
        if length == 0:
            return {}
        return json.loads(self.rfile.read(length) or b"{}")

    def do_GET(self):
        if not self.authorised():
            return
        parsed = urlparse(self.path)
        if parsed.path == "/health":
            return self.reply(
                {
                    "schema_version": 1,
                    "status": "ok",
                    "warm": True,
                    "ttucs_version": "0.4.0-stub",
                    "ucs_version": "8.2.1",
                    "model": {
                        "name": "slate-classifier",
                        "version": "0.1.0-stub",
                        "source": "stub",
                        "manifest_verified": True,
                        "manifest_error": None,
                        "path": None,
                    },
                    "offline": True,
                    "device": "cpu",
                    "unknown_threshold": 0.35,
                    "category_threshold": 0.55,
                    "top_k": 5,
                    "limits": {
                        "max_texts": 512,
                        "max_body_bytes": 1048576,
                        "max_top_k": 20,
                    },
                }
            )
        if parsed.path == "/taxonomy/search":
            query = (parse_qs(parsed.query).get("q") or [""])[0].lower()
            limit = int((parse_qs(parsed.query).get("limit") or ["20"])[0])
            hits = [
                entry(row)
                for row in TAXONOMY
                if query in row[0].lower() or query in row[3].lower()
            ][:limit]
            return self.reply({"schema_version": 1, "entries": hits})
        if parsed.path.startswith("/taxonomy/"):
            cat_id = parsed.path.rsplit("/", 1)[-1]
            row = BY_ID.get(cat_id)
            if row is None:
                return self.reply({"error": "unknown cat_id"}, 404)
            return self.reply({"schema_version": 1, "entry": entry(row)})
        return self.reply({"error": "not found"}, 404)

    def do_POST(self):
        if not self.authorised():
            return
        path = self.path.split("?")[0]
        payload = self.body()
        if path == "/parse":
            texts = payload.get("texts") or []
            return self.reply(
                {"schema_version": 1, "slates": [slate(text) for text in texts]}
            )
        if path == "/predict":
            texts = payload.get("texts") or []
            return self.reply(
                {
                    "schema_version": 1,
                    "predictions": [
                        prediction(text, index) for index, text in enumerate(texts)
                    ],
                }
            )
        if path == "/transcribe":
            time.sleep(TRANSCRIBE_DELAY)
            return self.reply(
                {
                    "segments": [
                        {
                            "start_ms": 0,
                            "end_ms": 2400,
                            "text": "door creak wooden slow take three",
                        }
                    ]
                }
            )
        if path == "/transcribe/cancel":
            return self.reply({"cancelled": True})
        if path == "/pick/folder":
            return self.reply({"path": FIXTURE_ROOT})
        if path == "/scan":
            root = payload.get("root") or FIXTURE_ROOT
            return self.reply(
                {
                    "root": root,
                    "files": [
                        {"path": f"{root}/{name}", "name": name} for name in FIXTURE_FILES
                    ],
                    "skipped": [{"path": f"{root}/notes.txt", "reason": "not_audio"}],
                    "unreadable": [],
                }
            )
        if path == "/probe":
            return self.reply(
                {
                    "path": payload.get("path", ""),
                    "source": {
                        "format": "WAV",
                        "sample_rate": 96000,
                        "channels": 1,
                        "layout": "mono",
                        "bits_per_sample": 24,
                        "duration_seconds": 4.5,
                    },
                }
            )
        if path == "/shutdown":
            return self.reply({"schema_version": 1, "ok": True})
        return self.reply({"error": "not found"}, 404)


def main(argv=None):
    """Parse the arguments and serve until interrupted."""
    global TOKEN, TRANSCRIBE_DELAY
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--port", type=int, default=8799)
    parser.add_argument("--token", default="stub-token")
    parser.add_argument(
        "--transcribe-delay",
        type=float,
        default=0.0,
        help="seconds /transcribe sleeps, so a cancel can be clicked mid-run",
    )
    arguments = parser.parse_args(argv)
    TOKEN = arguments.token
    TRANSCRIBE_DELAY = arguments.transcribe_delay
    server = ThreadingHTTPServer(("127.0.0.1", arguments.port), Handler)
    sys.stderr.write("stub engine on 127.0.0.1:%d\n" % arguments.port)
    try:
        server.serve_forever()
    except KeyboardInterrupt:
        pass
    finally:
        server.server_close()
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
