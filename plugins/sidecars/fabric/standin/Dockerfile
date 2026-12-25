# ***
#
# Dokime
#
# SPDX-License-Identifier: Apache-2.0
#
# ***

# Fabric stand-in: OneLake and Microsoft sign-in on http://localhost:7443 for trying the Microsoft Fabric plugin.
# Build from the repository root: docker build -f plugins/sidecars/fabric/standin/Dockerfile .

FROM rust:1.101.0-bookworm AS build
# The installed toolchain builds it; the repository's toolchain file would also fetch components the build doesn't use.
ENV RUSTUP_TOOLCHAIN=1.101.0
WORKDIR /source
COPY . .
RUN cargo build --release --locked -p plugin-fabric-standin

FROM debian:bookworm-slim
COPY --from=build /source/target/release/fabric-standin /usr/local/bin/fabric-standin
ENV STANDIN_ADDRESS=0.0.0.0:7443 STANDIN_ROOT=/data
VOLUME /data
EXPOSE 7443
ENTRYPOINT ["fabric-standin"]
