"""Create or inspect a synthetic CC Switch v30 database for a startup smoke test."""
import argparse
import json
from pathlib import Path
import sqlite3
import sys

FIXTURE = (Path(__file__).resolve().parents[2] / "src-tauri/src/database/fixtures"
           / "upstream-4.0.46-v30.sql")
APPS = ("claude", "codex", "gemini", "grokbuild", "agy")
LIVE_BACKUPS = [
    ("claude", json.dumps({"env": {"ANTHROPIC_BASE_URL": "https://cc.example.invalid",
                                   "ANTHROPIC_AUTH_TOKEN": "fixture-cc-only"}}),
     "2026-01-01T00:00:00Z"),
    ("codex", json.dumps({"auth": {"OPENAI_API_KEY": "fixture-codex-only"},
                         "config": 'model_provider = "synthetic-old"\n'}),
     "2026-01-02T00:00:00Z"),
]


def seed(path: Path, case: str = "seed") -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    with path.open("xb"):
        pass
    db = sqlite3.connect(path)
    try:
        if case == "seed-unknown":
            with db:
                db.executescript("CREATE TABLE unrecognized(name TEXT); PRAGMA user_version=30;")
            return
        fixture = FIXTURE.with_name("cr-r1-v29.sql") if case == "seed-v29" else FIXTURE
        db.executescript(fixture.read_text(encoding="utf-8"))
        if case == "seed-historical":
            migrations = FIXTURE.with_name("historical-v30-migrations.sql")
            db.executescript(migrations.read_text(encoding="utf-8"))
        if case == "seed-v29":
            with db:
                db.execute("INSERT INTO settings(key,value) VALUES('gui-synthetic-marker','v29-stable')")
            return
        with db:
            db.executemany(
                "INSERT INTO proxy_config(app_type,proxy_enabled,enabled,listen_port) VALUES(?,?,?,?)",
                [(a, int(a in ("claude", "codex")), int(a in ("claude", "codex")), 15721)
                 for a in APPS],
            )
            db.execute("UPDATE proxy_config SET listen_port=19091, max_retries=9 WHERE app_type='agy'")
            config = json.dumps({"env": {"ANTHROPIC_BASE_URL": "https://probe.example.invalid",
                                         "ANTHROPIC_AUTH_TOKEN": "fixture-only"}})
            db.execute("INSERT INTO providers(id,app_type,name,settings_config,is_current) VALUES(?,?,?,?,?)",
                       ("gui-synthetic", "claude", "Coexisting CC" if case == "seed-coexist" else "GUI Synthetic",
                        config, case == "seed-claimed-route"))
            db.execute("INSERT INTO provider_endpoints(provider_id,app_type,url) VALUES(?,?,?)",
                       ("gui-synthetic", "claude", "https://probe.example.invalid"))
            db.executemany("INSERT INTO proxy_live_backup(app_type,original_config,backed_up_at) "
                           "VALUES(?,?,?)", LIVE_BACKUPS)
            db.execute("INSERT INTO settings(key,value) VALUES(?,?)",
                       ("gui-synthetic-marker", "v30-中文"))
    finally:
        db.close()


def verify(path: Path, case: str = "verify") -> None:
    db = sqlite3.connect(path.resolve().as_uri() + "?mode=ro", uri=True)
    try:
        if case == "verify-v29":
            assert db.execute("PRAGMA user_version").fetchone() == (29,)
            assert db.execute("SELECT value FROM settings WHERE key='gui-synthetic-marker'").fetchone() == ("v29-stable",)
            return
        assert db.execute("PRAGMA user_version").fetchone() == (30,)
        assert db.execute("SELECT listen_port,max_retries FROM proxy_config WHERE app_type='agy'").fetchone() == (19091, 9)
        assert db.execute("PRAGMA quick_check").fetchall() == [("ok",)]
        assert db.execute("PRAGMA foreign_key_check").fetchall() == []
        assert db.execute("SELECT name FROM providers WHERE id=? AND app_type=?",
                          ("gui-synthetic", "claude")).fetchone() == ("GUI Synthetic",)
        assert db.execute("SELECT url FROM provider_endpoints WHERE provider_id=? AND app_type=?",
                          ("gui-synthetic", "claude")).fetchall() == [("https://probe.example.invalid",)]
        assert db.execute("SELECT value FROM settings WHERE key=?",
                          ("gui-synthetic-marker",)).fetchone() == ("v30-中文",)
        preserved = db.execute("SELECT app_type,original_config,backed_up_at FROM proxy_live_backup "
                               "WHERE app_type IN ('claude','codex') ORDER BY app_type").fetchall()
        assert preserved == LIVE_BACKUPS, preserved
        actual = set(db.execute("SELECT app_type FROM proxy_config"))
        assert actual == {(name,) for name in APPS}, actual
    finally:
        db.close()


def hold_exclusive_lock(path: Path) -> None:
    db = sqlite3.connect(path.resolve().as_uri() + "?mode=rw", uri=True)
    try:
        db.execute("BEGIN EXCLUSIVE")
        print("locked", flush=True)
        sys.stdin.read(1)
        db.rollback()
    finally:
        db.close()


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("action", choices=("seed", "seed-historical", "seed-coexist", "seed-claimed-route", "seed-v29", "seed-unknown", "verify", "verify-v29", "hold-exclusive"))
    parser.add_argument("database", type=Path)
    args = parser.parse_args()
    if args.action == "hold-exclusive":
        hold_exclusive_lock(args.database)
    else:
        (seed if args.action.startswith("seed") else verify)(args.database, args.action)
