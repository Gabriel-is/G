library(dplyr)
library(readr)
library(lubridate)
sales <- read_csv("tests/data/dates.csv", show_col_types = FALSE)
cutoff <- as.Date("2023-06-30")
result <- sales |>
  filter(day > cutoff | is.na(day)) |>
  mutate(
    y = year(day), m = month(day), d = day(day),
    wd = wday(day), q = quarter(day), yd = yday(day),
    next_week = day + 7,
    age = as.numeric(as.Date("2024-12-31") - day),
    ym = format(day, "%Y-%m"),
    late = day >= ymd("2024-06-01")
  ) |>
  group_by(store, y) |>
  mutate(first_day = min(day, na.rm = TRUE), gap = as.numeric(day - lag(day))) |>
  ungroup() |>
  arrange(day, id)
