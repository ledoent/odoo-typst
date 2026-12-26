FROM rust:1-slim-trixie AS build
WORKDIR /src
COPY Cargo.toml Cargo.lock ./
# Build the dependencies on their own first, so that they stay cached.
RUN mkdir src && echo 'fn main() {}' > src/main.rs && touch src/lib.rs \
    && cargo build --release --locked && rm -r src
COPY src src
RUN touch src/main.rs src/lib.rs && cargo build --release --locked

FROM debian:trixie-slim
# Liberation for Arial, Helvetica and the like, DejaVu and Noto CJK as in Odoo's own image, and
# the rest of Noto Sans for the scripts that Odoo's stylesheet loads from the network. Roboto
# because Debian's Odoo package, and so its image, only links to that package's files.
RUN apt-get update && apt-get install -y --no-install-recommends \
        fonts-liberation fonts-dejavu-core fonts-noto-core fonts-noto-cjk \
        fonts-roboto-unhinted \
    && rm -rf /var/lib/apt/lists/*
COPY --from=build /src/target/release/odoo-typst /usr/local/bin/
# Reports are set in the fonts and icons Odoo ships: mount its addons/web/static on /web.
ENV ODOO_TYPST_FONTS=/web/fonts:/web/src/libs/materialsymbols:/web/lib/odoo_ui_icons/fonts
ENV ODOO_TYPST_BIND=0.0.0.0 PORT=7777
EXPOSE 7777
USER nobody
ENTRYPOINT ["odoo-typst"]
