# The official Odoo image, with one other PDF engine each.
FROM odoo:20.0 AS wkhtmltopdf

FROM wkhtmltopdf AS pdfkiln
ARG PDFKILN=1.7.0-1
USER root
# As its README says. The package replaces wkhtmltopdf.
RUN curl -fsS https://apt.pdfkiln.org/pdfkiln-archive-keyring.asc -o /usr/share/keyrings/pdfkiln-archive-keyring.asc \
    && printf 'Types: deb\nURIs: https://apt.pdfkiln.org\nSuites: stable\nComponents: main\nSigned-By: /usr/share/keyrings/pdfkiln-archive-keyring.asc\n' \
       > /etc/apt/sources.list.d/pdfkiln.sources \
    && apt-get update && apt-get install -y "pdfkiln=$PDFKILN" && wkhtmltopdf --version | grep -q pdfkiln
USER odoo

FROM wkhtmltopdf AS paper-muncher
ARG PM=0.11.0
USER root
RUN curl -fsSLo /tmp/pm.deb "https://github.com/odoo/paper-muncher/releases/download/v${PM}/paper-muncher_v${PM}_noble_amd64.deb" \
    && apt-get update && apt-get install -y /tmp/pm.deb && rm /tmp/pm.deb
ENV PATH=/opt/paper-muncher/bin:$PATH
USER odoo
