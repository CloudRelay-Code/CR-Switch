FROM golang:1.26.11-alpine AS build
WORKDIR /src
COPY gateway/cursor/go.mod gateway/cursor/go.sum ./
RUN go mod download
COPY gateway/cursor/ ./
RUN CGO_ENABLED=0 go build -mod=readonly -trimpath -ldflags="-s -w" -o /out/crs-cursor ./cmd/crs-cursor \
    && mkdir -p /private-data && chmod 700 /private-data

FROM scratch
COPY --from=build /etc/ssl/certs/ca-certificates.crt /etc/ssl/certs/
COPY --from=build /out/crs-cursor /crs-cursor
COPY --from=build --chown=65532:65532 /private-data /data
COPY THIRD_PARTY_NOTICES.md /THIRD_PARTY_NOTICES.md
USER 65532:65532
ENTRYPOINT ["/crs-cursor"]
CMD ["serve", "--data-dir", "/data", "--listen", "0.0.0.0:8080"]
