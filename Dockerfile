# SentFinder MCP server in a container.
#
# Used by MCP directories (Glama) to start the server and list its tools, and handy
# for trying the MCP interface without installing anything:
#
#   docker build -t sentfinder-mcp .
#   docker run -i --rm sentfinder-mcp                     # stdio MCP, throwaway workspace
#   docker run -i --rm -v "$PWD/crew:/workspace" sentfinder-mcp   # persist the workspace
#
# This runs only the MCP server against a local workspace. Syncing with other devices
# (`sentfinder serve` / `join`) needs the desktop app or the CLI on the host.

FROM rust:1-bookworm AS build
WORKDIR /src
COPY . .
RUN cargo build --locked --release -p sentfinder-cli

FROM debian:bookworm-slim
RUN apt-get update \
 && apt-get install -y --no-install-recommends ca-certificates \
 && rm -rf /var/lib/apt/lists/*
COPY --from=build /src/target/release/sentfinder /usr/local/bin/sentfinder
ENV SENTFINDER_WORKSPACE=/workspace \
    SENTFINDER_AGENT=agent
# stdout carries the MCP protocol, so workspace creation logs go to stderr.
ENTRYPOINT ["/bin/sh", "-c", "[ -f \"$SENTFINDER_WORKSPACE/.sentfinder/workspace.json\" ] || sentfinder init \"$SENTFINDER_WORKSPACE\" 1>&2; exec sentfinder mcp \"$SENTFINDER_WORKSPACE\" --agent \"$SENTFINDER_AGENT\""]
