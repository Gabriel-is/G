library(dplyr)
library(readr)
shop <- read_csv("tests/data/shop.csv", show_col_types = FALSE)
result <- shop |>
  group_by(region) |>
  slice(2:3) |>
  ungroup() |>
  select(order_id, region)
