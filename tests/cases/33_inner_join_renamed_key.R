library(dplyr)
library(readr)
shop <- read_csv("tests/data/shop.csv", show_col_types = FALSE)
customers <- read_csv("tests/data/customers.csv", show_col_types = FALSE)
regions <- read_csv("tests/data/regions.csv", show_col_types = FALSE)
result <- shop |>
  select(order_id, region) |>
  filter(order_id <= 6) |>
  inner_join(regions, by = c("region" = "area"))
