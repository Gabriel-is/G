library(dplyr)
library(readr)
library(lubridate)
sales <- read_csv("tests/data/dates.csv", show_col_types = FALSE)
result <- sales |>
  filter(!is.na(day)) |>
  group_by(store, q = quarter(day), y = year(day)) |>
  summarise(first = min(day), last = max(day), n = n(), span = as.numeric(last - first), .groups = "drop") |>
  arrange(store, y, q)
