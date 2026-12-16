#!/usr/bin/env bash
# Verify a server's TLS key-exchange policy (DESIGN §8):
#   1. a client offering only X25519MLKEM768 must connect and negotiate it;
#   2. a client offering only classical groups (X25519, P-256) must be refused.
#
# Usage: scripts/check-pq.sh <host> [port]
# Needs OpenSSL >= 3.5. Set OPENSSL=/path/to/openssl to use a specific build.
# Exits 0 only if both expectations hold.
set -euo pipefail

host="${1:?usage: $0 <host> [port]}"
port="${2:-443}"
openssl="${OPENSSL:-openssl}"

version="$("$openssl" version | awk '{print $2}')"
IFS=. read -r major minor _ <<<"$version"
if (( major < 3 || (major == 3 && minor < 5) )); then
  echo "FAIL: OpenSSL >= 3.5 is required for X25519MLKEM768 (found $version)" >&2
  exit 2
fi

# probe <groups>: prints s_client output; returns s_client's exit status.
probe() {
  timeout 15 "$openssl" s_client -connect "$host:$port" -servername "$host" \
    -tls1_3 -groups "$1" </dev/null 2>&1
}

status=0

if out="$(probe X25519MLKEM768)" && grep -q "^New, TLSv1.3" <<<"$out"; then
  group="$(grep -E "Negotiated TLS1.3 group|Temp Key" <<<"$out" | head -n1 || true)"
  if grep -q "X25519MLKEM768" <<<"$group"; then
    echo "OK:   PQ handshake succeeded ($group)"
  else
    echo "FAIL: PQ handshake succeeded but X25519MLKEM768 not reported as negotiated: ${group:-no group line}" >&2
    status=1
  fi
else
  echo "FAIL: PQ-only (X25519MLKEM768) handshake did not succeed" >&2
  grep -iE "error|alert" <<<"$out" | head -n3 >&2 || true
  status=1
fi

if out="$(probe X25519:P-256)" && grep -q "^New, TLSv1.3" <<<"$out"; then
  echo "FAIL: classical-only (X25519:P-256) handshake was accepted" >&2
  status=1
else
  echo "OK:   classical-only handshake refused"
fi

exit "$status"
