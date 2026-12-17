library(dplyr)
library(readr)
shop <- read_csv("tests/data/shop.csv", show_col_types = FALSE)
result <- shop |>
  group_by(big = qty >= 3, item) |>
  summarise(n = n(), .groups = "drop")
