FROM docker.io/library/alpine:3.22

RUN apk add --no-cache bash coreutils curl findutils openssh-client-default openssl python3
COPY --chmod=0755 ygg-observer /usr/local/bin/ygg-observer

ENTRYPOINT ["/usr/local/bin/ygg-observer"]
