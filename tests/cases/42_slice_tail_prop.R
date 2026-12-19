library(dplyr)
library(readr)
shop <- read_csv("tests/data/shop.csv", show_col_types = FALSE)
result <- shop |>
  slice_tail(prop = 0.25) |>
  select(order_id)
