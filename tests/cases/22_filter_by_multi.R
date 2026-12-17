library(dplyr)
library(readr)
shop <- read_csv("tests/data/shop.csv", show_col_types = FALSE)
result <- shop |>
  filter(qty == max(qty, na.rm = TRUE), .by = c(customer, item)) |>
  mutate(n_item = n(), .by = item) |>
  select(order_id, customer, qty, n_item)
