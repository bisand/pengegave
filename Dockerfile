# Nothing but the static binary: no shell, no libc, no package manager.
# CI (.github/workflows/ci.yml) builds bin/<arch>/pengegave with cargo-zigbuild for musl.
FROM scratch
ARG TARGETARCH
COPY bin/${TARGETARCH}/pengegave /pengegave
USER 65534:65534
ENV LISTEN_ADDR=0.0.0.0:3000
EXPOSE 3000
ENTRYPOINT ["/pengegave"]
