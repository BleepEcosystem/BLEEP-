# BLEEP Validator Guide

The repository launcher is the operator interface. It creates the post-quantum validator identity, registers it, and starts the node.

## Prerequisites

Build the release node and install `curl`, `python3`, and `xxd`:

```bash
cargo build --release --bin bleep
```

Choose a seed peer supplied by the network operator. A seed is simply an existing BLEEP node address used to discover peers; it is not a private key or a special flag order.

Before starting a node, provision a unique random JWT secret for it and export it as standard base64-encoded `BLEEP_JWT_SECRET` (at least 32 decoded bytes). Never reuse the repository's old development secret. Operator registration is restricted to a system administrator, so also set `BLEEP_ADMIN_TOKEN` to a valid administrator token before running `init`. For example, generate secret material with `openssl rand -base64 32` and store it in your deployment secret manager.

## Fixed-committee internal testnet

For a multi-validator internal testnet, all nodes must start with the same active
validator committee. A newly initialized node otherwise creates its own
single-validator genesis registry; staking through another node's RPC creates a
candidate only on that RPC node and does not distribute an active committee.
The registration endpoint is therefore not a dynamic multi-node onboarding
workflow.

Generate one validator key directory per node, then create a single trusted
registry snapshot from those public identities. Keep the snapshot identical on
every node. The stake values below are configured voting weights; this bootstrap
does not bond funds and is only for a trusted internal testnet:

```bash
cargo build --release --bin bleep --bin bleep-cli --bin bleep-validator-keygen
target/release/bleep-validator-keygen /srv/bleep/validator-1
target/release/bleep-validator-keygen /srv/bleep/validator-2
target/release/bleep-validator-keygen /srv/bleep/validator-3
target/release/bleep-validator-keygen /srv/bleep/validator-4

target/release/bleep-validator-keygen registry /srv/bleep/validator-registry.json \
  validator-1 /srv/bleep/validator-1 1000000 \
  validator-2 /srv/bleep/validator-2 1000000 \
  validator-3 /srv/bleep/validator-3 1000000 \
  validator-4 /srv/bleep/validator-4 1000000
```

Start each node with its own key/state directory and the shared registry file.
Use the same network mode and chain ID on every node, and do not submit
transactions until all four nodes are healthy and connected:

For a local-only benchmark that needs to register a DApp, set these variables
for every node before starting it, use `--network dev` instead of the
`--network testnet` shown in the example, and bind its RPC endpoint to loopback.
The development admin is created in memory at startup:

```bash
export BLEEP_NETWORK_MODE=dev
export BLEEP_ENABLE_DEV_ADMIN=true
export BLEEP_DEV_ADMIN_PASSWORD="$(openssl rand -hex 32)"
export BLEEP_FAUCET_ENABLED=true
export BLEEP_P2P_MAX_FRAME_BYTES=16777216
export BLEEP_DEV_TX_REPLAY_WINDOW_SECS=7200
```

The local faucet is disabled unless `BLEEP_FAUCET_ENABLED=true` is explicitly
set in dev/test mode. Each node maintains its own faucet balance and cooldown.

For transaction-load tests that create large PBFT proposals, set the frame limit
to the same value on all four nodes. The default remains 2 MiB; this dev/test
override is capped at 16 MiB and increases per-connection frame memory use.
Dev/test block proposals are limited to 64 transactions to stay below this
ceiling. Never raise the frame limit on a public network. The optional
transaction replay-window override above is dev/test-only, capped at two hours,
and leaves the normal 30-second default unchanged when omitted; transaction
nonces are still enforced.

The dev faucet updates only the node that receives the request. Before a
multi-node load test, request a drip for the same benchmark wallet address from
each node and verify the resulting account balances and nonces match; otherwise
validators will reject blocks whose state transition they cannot reproduce.

```bash
BLEEP_VALIDATOR_REGISTRY_FILE=/srv/bleep/validator-registry.json \
BLEEP_JWT_SECRET='BASE64_SECRET_FOR_THIS_NODE' \
./scripts/run-validator.sh run --name validator-1 \
  --network dev --state-dir /srv/bleep/validator-1 \
  --seed <seed-ip>:7700 --rpc-url http://<seed-host>:8545 \
  --p2p-port 7700 --rpc-port 8545
```

Repeat with each node's own directory and ports. P2P seed addresses must be IP
literals in `IP:PORT` form; the RPC URL may use a DNS name. The registry
bootstrap is applied only to a fresh height-zero state, validates that the local
signing key belongs to an active member, and is then persisted locally. On
restart, a configured bootstrap file must match the persisted registry. This is
a trusted, fixed committee for private testnets; it is not a substitute for
consensus-governed validator onboarding on a public network.

After all four RPCs report four active validators, run the 1,000-transaction
multi-node finality check:

```bash
# Log in to the local development admin and register a benchmark DApp.
ADMIN_TOKEN=$(curl -fsS http://127.0.0.1:8545/rpc/auth/login \
  -H 'Content-Type: application/json' \
  --data "{\"identity_id\":\"local-dev-admin\",\"password\":\"$BLEEP_DEV_ADMIN_PASSWORD\"}" |
  python3 -c 'import json,sys; print(json.load(sys.stdin)["token"])')
DAPP_TOKEN=$(curl -fsS http://127.0.0.1:8545/rpc/auth/register/dapp \
  -H 'Content-Type: application/json' \
  -H "Authorization: Bearer $ADMIN_TOKEN" \
  --data "{\"developer_handle\":\"benchmark-$(date +%s)\",\"display_name\":\"Internal benchmark\",\"password\":\"$(openssl rand -hex 32)\"}" |
  python3 -c 'import json,sys; print(json.load(sys.stdin)["token"])')

BLEEP_RPC=http://127.0.0.1:8545 \
BLEEP_TPS_PEERS=http://127.0.0.1:8546,http://127.0.0.1:8547,http://127.0.0.1:8548 \
BLEEP_TPS_MIN_VALIDATORS=4 \
BLEEP_TPS_MIN_PEERS=1 \
BLEEP_TPS_REQUIRE_ALL_PEERS=1 \
BLEEP_TPS_COUNT=1000 \
BLEEP_JWT_TOKEN="$DAPP_TOKEN" \
bash ./test_tps.sh
```

The development admin is created in memory at startup and requires an explicit
dev/test network mode, explicit opt-in, and a password of at least 32
characters. Keep this setting and the RPC endpoints on an isolated local
network; never enable it on a public testnet or mainnet. For remote/private
testnets, use an existing administrator token instead.

## Single-validator/operator registration

```bash
./scripts/run-validator.sh init \
  --name validator-1 \
  --seed seed.example.org:7700 \
  --rpc-url https://seed.example.org:8545 \
  --p2p-port 7700 \
  --rpc-port 8545 \
  --stake 1000000 \
  --address <YOUR_BLEEP_ADDRESS>
```

`init` performs the following steps:

- Creates `~/.bleep/validators/validator-1/state/`.
- Generates real ML-KEM-1024 and SPHINCS+-SHAKE-256f-simple keys if they are absent. Re-running it never regenerates existing keys.
- Creates an operator session and performs registration through RPC.
- On testnet, requests one faucet drip when the configured account balance is below the requested stake. Faucet top-up is never attempted on mainnet.
- Writes `~/.bleep/validators/validator-1/config.toml`.
- Prints one prominent backup instruction for `validator.key`.
- Starts the validator.

The private key files are in the state directory. Back up `validator.key` and protect the backup. Losing it loses the validator identity and stake.

## Restart

The saved configuration supplies the ports, state directory, binary, RPC endpoint, seed, network, and stake:

```bash
./scripts/run-validator.sh run --name validator-1
```

The restart path runs the preflight checks before starting the node.

## Preflight and status

```bash
./scripts/run-validator.sh doctor --name validator-1
./scripts/run-validator.sh status --name validator-1
```

`doctor` checks the binary, both local ports, seed/RPC reachability, clock synchronization, and account balance when an address is configured. It stops with one concise sentence on failure.

`status` reports active/inactive state, current stake, peer count, and the latest chain height exposed by the node.

## Start at boot

Install a per-user systemd unit during initialization:

```bash
./scripts/run-validator.sh init --name validator-1 --seed seed.example.org:7700 --install-service
```

The unit restarts the validator after failures and survives terminal closure. The launcher stores `BLEEP_JWT_SECRET` in a mode-0600 environment file for that unit; protect the validator state directory. On systems without systemd, configure `BLEEP_JWT_SECRET` in the platform's secret manager and run the launcher from the service manager using the `run --name validator-1` command.

## Configuration

The generated TOML is the source of truth for restarts. Change it deliberately, then run `doctor` before restarting. Do not commit the state directory, `validator.key`, or the generated operator password.
