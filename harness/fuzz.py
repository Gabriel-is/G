#!/usr/bin/env python3
"""Differential fuzzer: random dplyr pipelines over random messy frames,
run under GNU R and g, compared the same way as harness/difftest.py.

Usage: python3 harness/fuzz.py [--seed N] [--cases N] [--keep DIR]

Each disagreement is written to DIR (default fuzz-out/) as a standalone
case (script + CSV) that can be promoted into tests/cases/. Cases where g
says "not ported" (exit 3/4) are counted, not reported. Exit code is 1 if
any case FAILs.
"""
import argparse, csv, datetime, os, random, subprocess, sys, tempfile

sys.path.insert(0, os.path.dirname(__file__))
from difftest import compare, read  # noqa: E402

ap = argparse.ArgumentParser()
ap.add_argument("--seed", type=int, default=1)
ap.add_argument("--cases", type=int, default=200)
ap.add_argument("--keep", default="fuzz-out")
ap.add_argument("--g", default="target/release/g")
args = ap.parse_args()
rng = random.Random(args.seed)

STRS = ["a", "b", "c", "Ä", "ß", "B", "a b"]

def gen_data(path):
    n = rng.choice([1, 2, 3, 5, 8, 13, 30])
    with open(path, "w", newline="") as f:
        w = csv.writer(f)
        w.writerow(["g1", "g2", "n1", "n2", "n3", "dt"])
        for i in range(n):
            def num(kind):
                if rng.random() < 0.15:
                    return "NA"
                if kind == "half":
                    return str(rng.randint(-6, 6) / 2)
                if kind == "tie":
                    return str(rng.choice([1, 1, 2, 2, 3]))
                return f"{rng.uniform(-100, 100):.3f}"
            w.writerow([
                "NA" if rng.random() < 0.1 else rng.choice(STRS),
                rng.choice(["x", "y"]),
                num(rng.choice(["half", "tie", "real"])),
                num("tie"),
                num("real"),
                "NA" if rng.random() < 0.1 else (datetime.date(2023, 12, 25) + datetime.timedelta(days=rng.randint(0, 90))).isoformat(),
            ])

class Pipe:
    def __init__(self):
        self.num = ["n1", "n2", "n3"]
        self.chr = ["g1", "g2"]
        self.dts = ["dt"]
        self.fcts = {}
        self.grouped = []
        self.k = 0

    def fresh(self):
        self.k += 1
        return f"v{self.k}"

    def nexpr(self, depth=0):
        c = rng.choice(self.num)
        if depth > 1:
            return c
        opts = [
            lambda: c,
            lambda: f"{c} + {self.nexpr(depth + 1)}",
            lambda: f"{c} * {rng.choice([2, -1, 0.5])}",
            lambda: f"{c} / {rng.choice([2, 3, 7])}",
            lambda: f"round({c} / 3, {rng.choice([0, 1, 2])})",
            lambda: f"abs({c})",
            lambda: f"{c} %% {rng.choice([2, 3, -3])}",
            lambda: f"{c} %/% {rng.choice([2, 3])}",
            lambda: f"ifelse({c} > {rng.randint(-2, 2)}, {self.nexpr(depth + 1)}, -1)",
            lambda: f"case_when({c} > 1 ~ 1, {c} < -1 ~ -1, .default = 0)",
        ]
        return rng.choice(opts)()

    def cond(self):
        c, s = rng.choice(self.num), rng.choice(self.chr) if self.chr else None
        opts = [lambda: f"{c} > {rng.randint(-3, 3)}", lambda: f"!is.na({c})", lambda: f"is.na({c}) | {c} < 0"]
        if s:
            opts += [lambda: f'{s} %in% c("a", "Ä")', lambda: f'{s} == "x" & {c} >= 1', lambda: f"!is.na({s})"]
        return rng.choice(opts)()

    def agg(self):
        c = rng.choice(self.num)
        na = rng.choice(["", ", na.rm = TRUE"])
        f = rng.choice(["mean", "sum", "min", "max", "median", "sd"])
        if rng.random() < 0.2:
            return "n()"
        if rng.random() < 0.1 and self.chr:
            return f"n_distinct({rng.choice(self.chr)})"
        return f"{f}({c}{na})"

    def step(self):
        kinds = ["filter", "mutate", "arrange", "summarise", "count", "distinct", "select", "gmutate", "gfilter",
                 "bysum", "bymutate", "rank", "across_m", "across_s", "chain", "gbexpr",
                 "dfilter", "dparts", "ddiff", "dsum", "fct", "fct_rev", "str_m", "str_f", "str_num"]
        if not self.num:
            kinds = ["arrange", "distinct"] if self.chr else ["arrange"]
        kind = rng.choice(kinds)
        if kind == "filter":
            return f"filter({self.cond()})"
        if kind == "mutate":
            v = self.fresh()
            e = self.nexpr()
            self.num.append(v)
            return f"mutate({v} = {e})"
        if kind == "arrange":
            cols = rng.sample(self.num + self.chr + self.dts, k=min(len(self.num + self.chr + self.dts), rng.randint(1, 2)))
            return "arrange(" + ", ".join(f"desc({c})" if rng.random() < 0.4 else c for c in cols) + ")"
        if kind == "summarise" and self.chr:
            keys = rng.sample(self.chr, k=rng.randint(1, len(self.chr)))
            aggs = {}
            for _ in range(rng.randint(1, 3)):
                aggs[self.fresh()] = self.agg()
            self.chr, self.num = keys, list(aggs)
            self.dts = []
            body = ", ".join(f"{k} = {v}" for k, v in aggs.items())
            return f"group_by({', '.join(keys)}) |> summarise({body}, .groups = \"drop\")"
        if kind == "count" and self.chr:
            keys = rng.sample(self.chr, k=rng.randint(1, len(self.chr)))
            self.chr, self.num = keys, ["n"]
            self.dts = []
            return f"count({', '.join(keys)})"
        if kind == "distinct" and self.chr:
            keys = rng.sample(self.chr, k=rng.randint(1, len(self.chr)))
            self.chr, self.num = keys, []
            self.dts = []
            return f"distinct({', '.join(keys)})"
        if kind == "select":
            keep = rng.sample(self.num + self.chr + self.dts, k=rng.randint(1, len(self.num + self.chr + self.dts)))
            self.num = [c for c in self.num if c in keep]
            self.chr = [c for c in self.chr if c in keep]
            self.dts = [c for c in self.dts if c in keep]
            return f"select({', '.join(keep)})"
        if kind == "gmutate" and self.chr:
            v = self.fresh()
            e = f"{rng.choice(self.num)} - mean({rng.choice(self.num)}, na.rm = TRUE)"
            self.num.append(v)
            return f"group_by({rng.choice(self.chr)}) |> mutate({v} = {e}) |> ungroup()"
        if kind == "gfilter" and self.chr:
            c = rng.choice(self.num)
            return f"group_by({rng.choice(self.chr)}) |> filter({c} >= median({c}, na.rm = TRUE)) |> ungroup()"
        if kind == "bysum" and self.chr:
            keys = rng.sample(self.chr, k=rng.randint(1, len(self.chr)))
            aggs = {self.fresh(): self.agg() for _ in range(rng.randint(1, 2))}
            self.chr, self.num = keys, list(aggs)
            self.dts = []
            by = keys[0] if len(keys) == 1 else "c(" + ", ".join(keys) + ")"
            return "summarise(" + ", ".join(f"{k} = {v}" for k, v in aggs.items()) + f", .by = {by})"
        if kind == "bymutate" and self.chr:
            v = self.fresh()
            c = rng.choice(self.num)
            self.num.append(v)
            return f"mutate({v} = {c} - mean({c}, na.rm = TRUE), .by = {rng.choice(self.chr)})"
        if kind == "rank":
            v = self.fresh()
            fn = rng.choice(["row_number", "min_rank", "dense_rank"])
            c = rng.choice(self.num)
            arg = rng.choice([c, f"desc({c})"]) if fn != "row_number" or rng.random() < 0.7 else ""
            self.num.append(v)
            grouped = self.chr and rng.random() < 0.5
            step = f"mutate({v} = {fn}({arg}))"
            return f"group_by({rng.choice(self.chr)}) |> {step} |> ungroup()" if grouped else step
        if kind == "across_m":
            cols = rng.sample(self.num, k=rng.randint(1, len(self.num)))
            fn = rng.choice(["\\(x) x * 2", "~ round(.x, 1)", "abs", "\\(x) x - mean(x, na.rm = TRUE)"])
            return f"mutate(across(c({', '.join(cols)}), {fn}))"
        if kind == "across_s" and self.chr:
            key = rng.choice(self.chr)
            cols = [c for c in self.num if c != key]
            if not cols:
                return f"filter({self.cond()})"
            cols = rng.sample(cols, k=rng.randint(1, len(cols)))
            fns = rng.choice([
                "\\(x) mean(x, na.rm = TRUE)",
                "list(lo = \\(x) min(x, na.rm = TRUE), hi = ~ max(.x, na.rm = TRUE))",
                "~ sum(.x)",
            ])
            names = []
            for c in cols:
                if fns.startswith("list("):
                    names += [f"{c}_lo", f"{c}_hi"]
                else:
                    names.append(c)
            self.chr, self.num = [key], names
            self.dts = []
            return f"group_by({key}) |> summarise(across(c({', '.join(cols)}), {fns}), .groups = \"drop\")"
        if kind == "chain" and self.chr:
            keys = rng.sample(self.chr, k=rng.randint(1, len(self.chr)))
            a, b, c = self.fresh(), self.fresh(), self.fresh()
            col = rng.choice(self.num)
            body = (f"{a} = sum({col}, na.rm = TRUE), {b} = n(), "
                    f"{c} = {rng.choice([f'{a} / {b}', f'round({a} * 2, 1)', f'{b} - 1', f'ifelse({b} > 1, {a}, 0)'])}")
            self.chr, self.num = keys, [a, b, c]
            self.dts = []
            return f"group_by({', '.join(keys)}) |> summarise({body}, .groups = \"drop\")"
        if kind == "gbexpr" and self.num:
            v = self.fresh()
            col = rng.choice(self.num)
            a = self.fresh()
            self.chr, self.num = [], [a]
            self.dts = []
            # computed key is numeric/logical; keep only the summary afterwards
            return (f"group_by({v} = {rng.choice([f'{col} > 0', f'{col} %/% 10'])}) |> "
                    f"summarise({a} = n(), .groups = \"drop\") |> select({a})")
        plain_chr = [c for c in self.chr if c not in self.fcts]
        if kind == "str_m" and plain_chr:
            c = rng.choice(plain_chr)
            v = self.fresh()
            e = rng.choice([
                f"str_to_upper({c})", f"str_to_lower({c})", f"str_sub({c}, {rng.choice([1, 2, -2])}, {rng.choice([1, 2, -1])})",
                f'str_replace_all({c}, "[ab]", "_")', f'str_c({c}, "-", {c})', f'str_pad({c}, 4, pad = "*")',
                f'str_replace({c}, "^(.)", "<\\\\1>")', f"str_trim(str_c(' ', {c}, ' '))", f'paste0({c}, "!")',
            ])
            self.chr.append(v)
            return f"mutate({v} = {e})"
        if kind == "str_f" and plain_chr:
            c = rng.choice(plain_chr)
            return rng.choice([f'filter(str_detect({c}, "^[a-c]"))', f'filter(!str_detect({c}, "b", negate = TRUE) | is.na({c}))',
                               f"filter(str_length({c}) > 1)", f'filter(grepl("a", {c}))'])
        if kind == "str_num" and self.num:
            c = rng.choice(self.num)
            v = self.fresh()
            self.chr.append(v)
            return rng.choice([f'mutate({v} = paste("v", {c}))', f"mutate({v} = as.character({c} * 1000))", f'mutate({v} = str_c({c}, "u"))'])
        if kind == "fct" and self.chr:
            c = rng.choice(self.chr)
            if c in self.fcts:
                return f"arrange({c})"
            if rng.random() < 0.5:
                levels = rng.sample(STRS + ["x", "y"], k=rng.randint(2, 6))
                self.fcts[c] = levels
                lv = ", ".join(f'"{l}"' for l in levels)
                return f"mutate({c} = factor({c}, levels = c({lv})))"
            self.fcts[c] = None
            return f"mutate({c} = factor({c}))"
        if kind == "fct_rev" and self.fcts:
            c = rng.choice(list(self.fcts))
            if c not in self.chr:
                return "arrange(" + (self.chr[0] if self.chr else self.num[0]) + ")" if (self.chr or self.num) else "ungroup()"
            v = self.fresh()
            self.num.append(v)
            return rng.choice([f"mutate({c} = fct_rev({c}))", f"mutate({v} = as.integer({c}))"])
        if kind == "dfilter" and self.dts:
            d = rng.choice(self.dts)
            day = (datetime.date(2023, 12, 25) + datetime.timedelta(days=rng.randint(0, 90))).isoformat()
            return rng.choice([f'filter({d} > as.Date("{day}"))', f'filter({d} <= "{day}" | is.na({d}))', f"filter(!is.na({d}))"])
        if kind == "dparts" and self.dts:
            d = rng.choice(self.dts)
            v = self.fresh()
            fn = rng.choice(["year", "month", "day", "wday", "yday", "quarter"])
            self.num.append(v)
            return f"mutate({v} = {fn}({d}))"
        if kind == "ddiff" and self.dts:
            d = rng.choice(self.dts)
            v, w = self.fresh(), self.fresh()
            self.num.append(v)
            self.dts.append(w)
            return f'mutate({v} = as.numeric({d} - as.Date("2024-01-01")), {w} = {d} + {rng.randint(-40, 40)})'
        if kind == "dsum" and self.dts and self.chr:
            key = rng.choice(self.chr)
            d = rng.choice(self.dts)
            a, b = self.fresh(), self.fresh()
            self.chr, self.num, self.dts = [key], [], [a, b]
            na = rng.choice(["", ", na.rm = TRUE"])
            return f"group_by({key}) |> summarise({a} = min({d}{na}), {b} = max({d}{na}), .groups = \"drop\")"
        return f"filter({self.cond()})" if self.num else "arrange(" + self.chr[0] + ")"

def gen_pipeline():
    p = Pipe()
    steps = [p.step() for _ in range(rng.randint(1, 4))]
    return " |>\n  ".join(["d"] + steps)

os.makedirs(args.keep, exist_ok=True)
fails, fallbacks, passes, rerr = 0, 0, 0, 0
with tempfile.TemporaryDirectory() as tmp:
    for i in range(args.cases):
        data = os.path.join(tmp, f"d{i}.csv")
        gen_data(data)
        pipe = gen_pipeline()
        body = f'library(dplyr)\nlibrary(readr)\nlibrary(lubridate)\nlibrary(forcats)\nlibrary(stringr)\nd <- read_csv("{data}", show_col_types = FALSE)\nresult <- {pipe}\n'
        r_out, g_out = os.path.join(tmp, "r.csv"), os.path.join(tmp, "g.csv")
        for p in (r_out, g_out):
            if os.path.exists(p):
                os.remove(p)
        open(os.path.join(tmp, "r.R"), "w").write(
            "suppressWarnings({\n" + body + "})\n" + f'readr::write_csv(result, "{r_out}", na = "NA")\n')
        open(os.path.join(tmp, "g.R"), "w").write(body + f'readr::write_csv(result, "{g_out}", na = "NA")\n')
        rp = subprocess.run(["Rscript", os.path.join(tmp, "r.R")], capture_output=True, text=True)
        if rp.returncode != 0:
            rerr += 1
            continue
        gp = subprocess.run([args.g, "--no-fallback", os.path.join(tmp, "g.R")], capture_output=True, text=True)
        if gp.returncode in (3, 4):
            fallbacks += 1
            continue
        why = gp.stderr.strip().splitlines()[-1] if gp.returncode != 0 else compare(read(r_out), read(g_out))
        if not why:
            passes += 1
            continue
        fails += 1
        case = os.path.join(args.keep, f"seed{args.seed}_{i:04d}")
        os.makedirs(case, exist_ok=True)
        csv_name = os.path.join(case, "data.csv")
        open(csv_name, "w").write(open(data).read())
        open(os.path.join(case, "case.R"), "w").write(body.replace(data, csv_name))
        open(os.path.join(case, "why.txt"), "w").write(why + "\n")
        print(f"FAIL {case}: {why}")

print(f"\nseed {args.seed}: {args.cases} cases  PASS {passes}  FAIL {fails}  not-ported {fallbacks}  R-error {rerr}")
sys.exit(1 if fails else 0)
