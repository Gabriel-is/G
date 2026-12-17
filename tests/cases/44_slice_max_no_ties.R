library(dplyr)
library(readr)
shop <- read_csv("tests/data/shop.csv", show_col_types = FALSE)
result <- shop |>
  slice_max(price, n = 2, with_ties = FALSE) |>
  select(order_id, price)
