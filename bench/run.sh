#!/usr/bin/env bash
# Print Odoo 20's own reports with every engine, on the official image with demo data.
#
#   bench/run.sh [engine ...]      wkhtmltopdf wkhtmltopdf-200 typst pdfkiln paper-muncher
#
# Needs Docker, curl and the network. Results in bench/out/<time>, and all of them from one
# run: engines timed on different days say nothing about each other. Paper Muncher has no
# arm64 build. The database and its files stay for the next run; to be rid of them:
#
#   docker rm -f typst-bench-db
#   docker volume rm typst-bench-data typst-bench-fonts
#   docker network rm typst-bench
#
# wkhtmltopdf waits a second on every print unless told otherwise; wkhtmltopdf-200 is told
# 200 ms, the shortest wait that never lost a line in our tests.
set -euo pipefail
cd "$(dirname "$0")"
ENGINES=("$@")
[ $# -gt 0 ] || ENGINES=(wkhtmltopdf wkhtmltopdf-200 typst pdfkiln paper-muncher)
MODULES=account,sale_management,sale_timesheet,sale_stock,purchase_stock,mrp_account,point_of_sale
MODULES+=,hr_skills,hr_expense,hr_holidays,stock_picking_batch,stock_landed_costs,event_sale,repair
MODULES+=,l10n_us,base_report_typst,base_report_paper_muncher
SECCOMP=https://raw.githubusercontent.com/pdfkiln/pdfkiln/1.7.0/docker/seccomp.json
ADDONS="$(cd ../addons && pwd)"
RUN="out/${RUN:-$(date +%Y%m%d-%H%M%S)}"
mkdir -p out && mkdir "$RUN"
# Both run with --rm, so stopping them is all there is to do.
cleanup() { docker stop -t 2 typst-bench-odoo typst-bench-service >/dev/null 2>&1 || true; }
trap cleanup EXIT
cleanup

wait_for() { # command
    for _ in $(seq 120); do "$@" >/dev/null 2>&1 && return; sleep 1; done
    echo "gave up waiting for: $*" >&2
    return 1
}

odoo() { # image, docker options --, odoo arguments
    local image=$1 options=()
    shift
    while [ "$1" != -- ]; do options+=("$1"); shift; done
    shift
    docker run --network typst-bench -e HOST=typst-bench-db -e USER=odoo -e PASSWORD=odoo \
        -v typst-bench-data:/var/lib/odoo -v "$ADDONS:/mnt/extra-addons:ro" "${options[@]}" "$image" odoo "$@"
}

docker network inspect typst-bench >/dev/null 2>&1 || docker network create typst-bench >/dev/null
if docker inspect typst-bench-db >/dev/null 2>&1; then
    docker start typst-bench-db >/dev/null
else
    docker run -d --name typst-bench-db --network typst-bench -e POSTGRES_USER=odoo \
        -e POSTGRES_PASSWORD=odoo -e POSTGRES_DB=postgres postgres:16-alpine >/dev/null
fi
wait_for docker exec typst-bench-db pg_isready -qh localhost -U odoo
docker build -q --target wkhtmltopdf -t typst-bench:wkhtmltopdf . >/dev/null
if [ ! -s out/targets.json ]; then
    echo "installing Odoo with demo data"
    odoo typst-bench:wkhtmltopdf --rm -- -d bench -i "$MODULES" --with-demo --stop-after-init \
        --max-cron-threads=0 >out/install.log 2>&1
    odoo typst-bench:wkhtmltopdf --rm -i -- shell -d bench --no-http <setup.py 2>out/setup.log |
        sed -n 's/^.*TARGETS //p' >out/targets.json
fi
# The fonts Odoo ships, for the Typst service. Some are links to files elsewhere in the image.
docker run --rm -u 0 -v typst-bench-fonts:/web odoo:20.0 \
    cp -rL /usr/lib/python3/dist-packages/odoo/addons/web/static/. /web/

anon() { # highest anonymous memory of a container so far, in MB, sampled inside it
    docker exec "$1" cat /tmp/anon 2>/dev/null || echo 0
}
watch_memory() {
    docker exec -d "$1" sh -c 'm=0; while :; do a=$(sed -n "s/^anon //p" /sys/fs/cgroup/memory.stat)
        [ "$a" -gt "$m" ] && m=$a && echo $((m / 1048576)) >/tmp/anon; sleep 0.1; done'
}

{
    echo "$(date -u +%F), $(docker info --format '{{.NCPU}} CPUs, {{.Architecture}}')"
    echo "odoo-typst $(git rev-parse --short HEAD)$(git diff --quiet HEAD -- .. || echo ' with changes')"
    docker run --rm typst-bench:wkhtmltopdf sh -c 'odoo --version; wkhtmltopdf --version'
} | tee "$RUN/versions.txt"
for engine in "${ENGINES[@]}"; do
    echo "== $engine"
    image=${engine%-200} name=wkhtmltopdf delay= options=()
    case $engine in
        wkhtmltopdf-200) delay=200 ;;
        typst)
            image=wkhtmltopdf name=typst options=(-e ODOO_TYPST_URL=http://typst-bench-service:7777)
            docker build -q -t odoo-typst .. >/dev/null
            docker run -d --rm --name typst-bench-service --network typst-bench \
                -v typst-bench-fonts:/web:ro odoo-typst >/dev/null
            watch_memory typst-bench-service
            ;;
        pdfkiln)
            curl -fsSo out/seccomp.json "$SECCOMP"
            options=(--security-opt "seccomp=$PWD/out/seccomp.json")
            ;;
        paper-muncher) name=paper-muncher ;;
    esac
    docker build -q --target "$image" -t "typst-bench:$image" . >/dev/null
    docker exec typst-bench-db psql -qU odoo bench -c "
        DELETE FROM ir_config_parameter WHERE key IN ('report.pdf_engine_default', 'report.print_delay');
        INSERT INTO ir_config_parameter (key, value) VALUES ('report.pdf_engine_default', '$name');
        INSERT INTO ir_config_parameter (key, value) SELECT 'report.print_delay', '$delay' WHERE '$delay' <> ''"
    odoo "typst-bench:$image" -d --rm --name typst-bench-odoo ${options[@]+"${options[@]}"} \
        -- -d bench --max-cron-threads=0 >/dev/null
    wait_for docker exec typst-bench-odoo curl -fso /dev/null http://localhost:8069/web/login
    watch_memory typst-bench-odoo
    docker cp -q client.py typst-bench-odoo:/tmp/ && docker cp -q out/targets.json typst-bench-odoo:/tmp/
    # Once to fill Odoo's own caches, then for the record.
    docker exec typst-bench-odoo python3 /tmp/client.py /tmp/targets.json /tmp/warm
    docker exec typst-bench-odoo python3 /tmp/client.py /tmp/targets.json /tmp/result
    docker cp -q typst-bench-odoo:/tmp/result "$RUN/$engine"
    echo "{\"odoo\": $(anon typst-bench-odoo), \"service\": $(anon typst-bench-service)}" >"$RUN/$engine/memory.json"
    docker logs typst-bench-odoo >"$RUN/$engine.log" 2>&1
    cleanup
done
docker run --rm -v "$PWD/..:/src:ro" python:3.13-slim sh -c \
    'pip install -q --root-user-action=ignore pymupdf 2>/dev/null; python /src/bench/table.py /src/bench/'"$RUN" | tee "$RUN/table.md"
