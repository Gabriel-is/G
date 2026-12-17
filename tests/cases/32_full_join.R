library(dplyr)
library(readr)
shop <- read_csv("tests/data/shop.csv", show_col_types = FALSE)
customers <- read_csv("tests/data/customers.csv", show_col_types = FALSE)
regions <- read_csv("tests/data/regions.csv", show_col_types = FALSE)
per_customer <- shop |>
  group_by(customer) |>
  summarise(orders = n(), .groups = "drop")
result <- per_customer |>
  full_join(customers |> select(customer, tier), by = "customer")
