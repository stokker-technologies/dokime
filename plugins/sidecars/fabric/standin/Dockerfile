# ***
#
# Dokime
#
# SPDX-License-Identifier: Apache-2.0
#
# ***

# Fabric stand-in: OneLake and Microsoft sign-in on http://localhost:7443 for trying the Microsoft Fabric plugin.
# Build from the repository root: docker build -f plugins/sidecars/fabric/standin/Dockerfile .

# The repository's toolchain file selects the exact Rust version.
FROM rust:1-bookworm AS build
WORKDIR /source
COPY . .
RUN cargo build --release --locked -p plugin-fabric-standin

FROM debian:bookworm-slim
COPY --from=build /source/target/release/fabric-standin /usr/local/bin/fabric-standin
ENV STANDIN_ADDRESS=0.0.0.0:7443 STANDIN_ROOT=/data
VOLUME /data
EXPOSE 7443
ENTRYPOINT ["fabric-standin"]
