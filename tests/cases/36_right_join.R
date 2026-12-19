library(dplyr)
library(readr)
shop <- read_csv("tests/data/shop.csv", show_col_types = FALSE)
customers <- read_csv("tests/data/customers.csv", show_col_types = FALSE)
regions <- read_csv("tests/data/regions.csv", show_col_types = FALSE)
late <- shop |>
  select(order_id, customer) |>
  filter(order_id >= 8)
result <- customers |>
  select(customer, tier) |>
  right_join(late, by = "customer")
