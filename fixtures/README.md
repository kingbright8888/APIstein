# Fixtures

Fictional data only (an order service). Used by tests and the trial guide.

- `orders.openapi.json` OpenAPI 3.0.3 spec (5 operations)
- `java-orders/` a tiny Spring Boot repo with a gateway module, a test controller and fake secret files that must be excluded
- `users-30.csv` synthetic accounts for data-driven stress (password/token columns are masked)
- `anomaly-cases.csv` negative-case table, `fuzz-dates.txt` custom fuzz list
- `sample.curl.txt` / `orders.postman.json` import samples
