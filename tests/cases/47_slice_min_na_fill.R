library(dplyr)
library(readr)
shop <- read_csv("tests/data/shop.csv", show_col_types = FALSE)
result <- shop |>
  filter(item != "apple") |>
  slice_min(qty, n = 4, by = item) |>
  select(order_id, item, qty)
