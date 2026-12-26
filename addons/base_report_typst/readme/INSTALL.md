The service runs beside Odoo and needs the fonts Odoo ships:

```sh
docker run -d -p 127.0.0.1:7777:7777 -v /path/to/odoo/addons/web/static:/web:ro odoo-typst
```

It has no authentication. Keep it on localhost or a private network.
