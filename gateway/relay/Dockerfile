FROM golang:1.26.11-alpine AS build
WORKDIR /src
COPY gateway/relay/go.mod gateway/relay/go.sum ./
RUN go mod download
COPY gateway/relay/ ./
RUN CGO_ENABLED=0 go build -mod=readonly -trimpath -ldflags="-s -w" -o /out/crs-relay ./cmd/crs-relay

FROM scratch
COPY --from=build /etc/ssl/certs/ca-certificates.crt /etc/ssl/certs/
COPY --from=build /out/crs-relay /crs-relay
COPY THIRD_PARTY_NOTICES.md /THIRD_PARTY_NOTICES.md
USER 65532:65532
ENTRYPOINT ["/crs-relay"]
CMD ["serve", "--listen", "0.0.0.0:8080", "--public-host", "remote.cloudrelay.cn", "--relay-secret-file", "/run/secrets/relay-secret"]
