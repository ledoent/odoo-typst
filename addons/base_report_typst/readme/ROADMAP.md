- Images and stylesheets on other servers are left out, with a warning in the log. The
  service opens no addresses, and the module only fetches from Odoo itself.
- Background images are not drawn, for example those of survey certificates and event
  badges. Neither are rotated boxes.
- Scripts in a report do not run. Page numbers are filled in.
- Images of a report (`_run_image_engine`) still need wkhtmltoimage.
