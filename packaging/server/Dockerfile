# figcraft-server in a container; setup in docs/server.md ("Deploy on a Linux server"). Build from
# the repository root:
#
#   docker login dhi.io
#   docker build -f packaging/server/Dockerfile -t figcraft-server .
#
# The bases are Docker Hardened Images: dhi.io wants a login (a free Docker account) to pull them.
#
# The image runs as an unprivileged user, keeps its files in the /data volume and reads
# /etc/figcraft-server/server.toml (listen on 0.0.0.0:47900, data in /data; mount your own to set
# public_url, or set it as FIGCRAFT_SERVER_PUBLIC_URL). `docker stop` sends SIGTERM: the server
# saves open files and stops gracefully. docker-compose.yml beside this file runs it with Compose.

FROM dhi.io/rust:1-debian13-dev@sha256:72a5ddba2c2266242d11ba4d7e44896ab85e70bdf5b609a8e06115ab99aabf3c AS build
WORKDIR /src
COPY . .
RUN cargo build --release --locked -p figcraft-server \
 && mkdir -p /out/data \
 && printf 'listen = "0.0.0.0:47900"\ndata = "/data"\n' > /out/server.toml

# glibc and libgcc only, no shell; the user is "nonroot", uid 65532.
FROM dhi.io/static:20250419-glibc-debian13@sha256:e19b3765a2eaa91d1f3635c725f24515b89598a5b9395dc9e72f30fe68e0c937
COPY --from=build /src/target/release/figcraft-server /usr/local/bin/figcraft-server
COPY --from=build /out/server.toml /etc/figcraft-server/server.toml
COPY --from=build --chown=65532:65532 /out/data /data
USER 65532:65532
VOLUME /data
EXPOSE 47900
STOPSIGNAL SIGTERM
# No curl in the image: the server asks itself for /healthz.
HEALTHCHECK --interval=30s --timeout=10s --start-period=10s   CMD ["/usr/local/bin/figcraft-server", "--config", "/etc/figcraft-server/server.toml", "healthcheck"]
ENTRYPOINT ["/usr/local/bin/figcraft-server", "--config", "/etc/figcraft-server/server.toml"]
