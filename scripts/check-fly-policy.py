#!/usr/bin/env python3
"""ADR 0001: Fly must pass TCP through on 443; TLS terminates in the app."""
import sys
import tomllib

with open(sys.argv[1] if len(sys.argv) > 1 else "fly.toml", "rb") as f:
    cfg = tomllib.load(f)

errors = []
if "http_service" in cfg:
    errors.append("[http_service] makes Fly's proxy terminate TLS")
ports = [p for s in cfg.get("services", []) for p in s.get("ports", [])]
for p in ports:
    if p.get("handlers"):
        errors.append(f"port {p.get('port')}: handlers {p['handlers']} must be empty or absent")
if not any(p.get("port") == 443 for p in ports):
    errors.append("no service exposes port 443")
for s in cfg.get("services", []):
    if s.get("protocol") != "tcp":
        errors.append(f"service protocol {s.get('protocol')!r} must be 'tcp'")

for e in errors:
    print(f"fly.toml: {e}")
sys.exit(1 if errors else 0)
