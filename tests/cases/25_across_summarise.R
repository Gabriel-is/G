library(dplyr)
library(readr)
shop <- read_csv("tests/data/shop.csv", show_col_types = FALSE)
result <- shop |>
  group_by(item) |>
  summarise(across(c(qty, price), ~ mean(.x, na.rm = TRUE)), .groups = "drop")
