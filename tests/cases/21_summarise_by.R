library(dplyr)
library(readr)
shop <- read_csv("tests/data/shop.csv", show_col_types = FALSE)
result <- shop |>
  summarise(orders = n(), units = sum(qty, na.rm = TRUE), first_day = first(day), .by = region)
