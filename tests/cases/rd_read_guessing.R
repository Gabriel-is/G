library(dplyr)
library(readr)
# readr's type guess on the first 1000 rows: dates, impossible dates, all-NA, near-dates
d <- read_csv("tests/data/guess.csv", show_col_types = FALSE)
result <- d |> mutate(later = d + 1, n_bad = is.na(bad), e2 = is.na(empty))
