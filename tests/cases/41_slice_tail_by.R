library(dplyr)
library(readr)
shop <- read_csv("tests/data/shop.csv", show_col_types = FALSE)
result <- shop |>
  slice_tail(n = 1, by = region) |>
  select(order_id, region)
