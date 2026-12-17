library(dplyr)
library(readr)
shop <- read_csv("tests/data/shop.csv", show_col_types = FALSE)
result <- shop |>
  select(order_id, qty, price) |>
  mutate(across(c(qty, price), \(x) x * 2, .names = "{.col}_x2")) |>
  filter(order_id <= 3)
