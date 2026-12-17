library(dplyr)
library(readr)
shop <- read_csv("tests/data/shop.csv", show_col_types = FALSE)
result <- shop |>
  mutate(nth = row_number(), spend = qty * price, cust_spend = sum(spend, na.rm = TRUE), .by = customer) |>
  mutate(qty_rank = row_number(qty)) |>
  select(order_id, customer, nth, spend, cust_spend, qty_rank)
