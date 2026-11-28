#!/bin/sh
# Starts a disposable TLS-only PostgreSQL for `cargo test tls -- --ignored`.
# Usage: scripts/tls-test-server.sh [port] ; prints the environment variables to export.
set -eu
PORT="${1:-5498}"
NAME="mantra-tls-pg"
DIR="${MANTRA_TLS_DIR:-$(mktemp -d)}"
mkdir -p "$DIR"
cd "$DIR"
openssl req -x509 -newkey rsa:2048 -nodes -days 2 -subj "/CN=Mantra Test CA" \
  -keyout ca.key -out ca.pem >/dev/null 2>&1
openssl req -newkey rsa:2048 -nodes -subj "/CN=localhost" \
  -keyout server.key -out server.csr >/dev/null 2>&1
printf 'subjectAltName=DNS:localhost,IP:127.0.0.1\n' > san.ext
openssl x509 -req -in server.csr -CA ca.pem -CAkey ca.key -CAcreateserial -days 2 \
  -extfile san.ext -out server.crt >/dev/null 2>&1
cat > pg_hba.conf <<'HBA'
local all all trust
hostnossl all all all reject
hostssl all all all scram-sha-256
HBA
chmod 644 server.crt pg_hba.conf ca.pem
chmod 600 server.key
docker rm -f "$NAME" >/dev/null 2>&1 || true
docker run -d --name "$NAME" -p "$PORT:5432" -e POSTGRES_PASSWORD=mantra_tls \
  -v "$DIR:/certs:ro" postgres:17-alpine \
  sh -c 'cp /certs/server.key /tmp/server.key && chown postgres /tmp/server.key && chmod 600 /tmp/server.key && exec docker-entrypoint.sh postgres -c ssl=on -c ssl_cert_file=/certs/server.crt -c ssl_key_file=/tmp/server.key -c hba_file=/certs/pg_hba.conf' >/dev/null
for _ in $(seq 1 30); do
  docker exec "$NAME" pg_isready -U postgres >/dev/null 2>&1 && break
  sleep 1
done
sleep 1
echo "export MANTRA_TEST_TLS_URL=postgres://postgres:mantra_tls@localhost:$PORT/postgres"
echo "export MANTRA_TEST_TLS_CA=$DIR/ca.pem"
