library(dplyr)
library(readr)
shop <- read_csv("tests/data/shop.csv", show_col_types = FALSE)
result <- shop |>
  group_by(customer) |>
  summarise(units = sum(qty, na.rm = TRUE), orders = n(), per_order = units / orders, .groups = "drop")
