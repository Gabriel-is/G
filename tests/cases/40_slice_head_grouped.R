library(dplyr)
library(readr)
shop <- read_csv("tests/data/shop.csv", show_col_types = FALSE)
result <- shop |>
  group_by(customer) |>
  slice_head(n = 2) |>
  ungroup() |>
  select(order_id, customer)
