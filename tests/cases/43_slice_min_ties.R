library(dplyr)
library(readr)
shop <- read_csv("tests/data/shop.csv", show_col_types = FALSE)
result <- shop |>
  group_by(item) |>
  slice_min(qty, n = 1) |>
  ungroup() |>
  select(order_id, item, qty)
