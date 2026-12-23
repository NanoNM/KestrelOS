#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""M3-4-D 独立算法向量生成器（主机侧，精确有理数）。

用途：在不依赖 Rust 实现的前提下，用 Python `fractions.Fraction` 按 DPS310 数据手册
§4.9.1 / §4.9.2 的公式算精确有理数解，再按驱动约定的舍入（四舍五入、半值远离零）得到
期望的整数结果（温度 m°C、压力 Pa）。这些期望值被抄进 `src/selftest.rs` 的 `m34d` 断言里，
实现与向量是两条独立的计算路径。

用法：python gen_dps310_vectors.py
"""
from fractions import Fraction

LIMIT_T = (-40000, 85000)
LIMIT_P = (30000, 120000)


def div_round(num: Fraction, den: int) -> int:
    """四舍五入、半值远离零（den > 0）。"""
    x = num / den
    sign = -1 if x < 0 else 1
    n = abs(x)
    q = n.numerator // n.denominator
    rem = n - q
    if rem >= Fraction(1, 2):
        q += 1
    return sign * q


def temperature_mc(c, t_raw, kt):
    # 数据手册 §4.9.2：T[°C] = c0/2 + c1 * T_raw/kT ；换算成 m°C（×1000）
    t_c = Fraction(c["c0"], 2) + Fraction(c["c1"] * t_raw, kt)
    return div_round(t_c * 1000, 1)


def pressure_pa(c, t_raw, p_raw, kt, kp):
    # 数据手册 §4.9.1（七项），全部按精确有理数计算
    pr = Fraction(p_raw, kp)
    tr = Fraction(t_raw, kt)
    p = (
        Fraction(c["c00"])
        + pr * (c["c10"] + pr * (c["c20"] + pr * c["c30"]))
        + tr * (c["c01"] + pr * (c["c11"] + pr * c["c21"]))
    )
    return div_round(p, 1), p


BASE = dict(c0=80, c1=-100, c00=70000, c10=62650, c01=-100, c11=200,
            c20=-100, c21=50, c30=-30)

VECTORS = [
    dict(name="v1 OSR 1x (kt=kp=524288), 场景：room temp / sea-level pressure",
         c=BASE, t_raw=104857, p_raw=262144, kt=524288, kp=524288),
    dict(name="v2 OSR 8x (kt=kp=7864320), 同一组系数、同一物理量、原始值按 15 倍缩放",
         c=BASE, t_raw=1572864, p_raw=3932160, kt=7864320, kp=7864320),
    dict(name="v3 temperature half-way positive (c0=0,c1=1,t=32768,kt=524288) -> 62.5 应进位到 63",
         c=dict(c0=0, c1=1, c00=101325, c10=0, c01=0, c11=0, c20=0, c21=0, c30=0),
         t_raw=32768, p_raw=0, kt=524288, kp=524288),
    dict(name="v4 temperature half-way negative (c0=0,c1=-1,t=32768,kt=524288) -> -62.5 应进位到 -63",
         c=dict(c0=0, c1=-1, c00=101325, c10=0, c01=0, c11=0, c20=0, c21=0, c30=0),
         t_raw=32768, p_raw=0, kt=524288, kp=524288),
    dict(name="v5 mixed OSR (kt=7864320, kp=1040384=2^13*127), 非 2 的幂分母下的舍入",
         c=dict(c0=80, c1=-100, c00=70000, c10=62650, c01=-100, c11=200,
                c20=-100, c21=50, c30=-30),
         t_raw=1572864, p_raw=520192, kt=7864320, kp=1040384),
    dict(name="v6 max-magnitude coefficients & full-scale raw (溢出边界 -> 越界 None)",
         c=dict(c0=-2048, c1=-2048, c00=-524288, c10=-524288, c01=-32768, c11=-32768,
                c20=-32768, c21=-32768, c30=-32768),
         t_raw=8388607, p_raw=8388607, kt=7864320, kp=7864320),
]

for v in VECTORS:
    c = v["c"]
    t = temperature_mc(c, v["t_raw"], v["kt"])
    p_round, p_exact = pressure_pa(c, v["t_raw"], v["p_raw"], v["kt"], v["kp"])
    print(f"== {v['name']}")
    print(f"   coeffs={c}")
    print(f"   t_raw={v['t_raw']} p_raw={v['p_raw']} kt={v['kt']} kp={v['kp']}")
    print(f"   temperature_mc = {t}  (in range: {LIMIT_T[0] <= t <= LIMIT_T[1]})")
    print(f"   pressure_exact = {p_exact.numerator}/{p_exact.denominator} = {float(p_exact):.6f} Pa")
    print(f"   pressure_pa    = {p_round}  (in range: {LIMIT_P[0] <= p_round <= LIMIT_P[1]})")
    # i128 分子上界检查（驱动内部通分后的中间量必须装进 i128）
    kt, kp = v["kt"], v["kp"]
    den = kt * kp ** 3
    num = (c["c00"] * den + v["p_raw"] * c["c10"] * kt * kp ** 2
           + v["p_raw"] ** 2 * c["c20"] * kt * kp + v["p_raw"] ** 3 * c["c30"] * kt
           + v["t_raw"] * c["c01"] * kp ** 3 + v["t_raw"] * v["p_raw"] * c["c11"] * kp ** 2
           + v["t_raw"] * v["p_raw"] ** 2 * c["c21"] * kp)
    print(f"   intermediate: denominator={den} numerator_abs={abs(num)} "
          f"(< 2^127: {abs(num) < 2 ** 127})")
    print()

# 舍入敏感度：证明"先整除 c0/2 再算"会丢 0.5 °C 分辨率
odd_c = dict(c0=41, c1=0, c00=0, c10=0, c01=0, c11=0, c20=0, c21=0, c30=0)
print("== rounding sensitivity with odd c0")
print(f"   exact (c0/2 = 20.5 C) : {temperature_mc(odd_c, 0, 524288)} mC")
print(f"   early-truncated c0/2 : {20 * 1000} mC   <- 说明不能先整除 c0")
