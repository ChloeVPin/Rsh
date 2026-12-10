zmodload zsh/mathfunc
print -- $(( atan(1, -1) )) $(( atan(0) )) $(( asinh(0) )) $(( acosh(1) )) $(( atanh(0) ))
print -- $(( expm1(0) )) $(( log1p(0) )) $(( log2(16) )) $(( logb(16) )) $(( ilogb(16) ))
print -- $(( fabs(-2.5) )) $(( fmod(-13.5, 5) )) $(( erf(0) )) $(( erfc(0) ))
print -- $(( gamma(5) )) $(( lgamma(-0.5) )) $(( signgam() ))
print -- $(( rint(2.5) )) $(( rint(3.5) )) $(( ldexp(1.5, 3) )) $(( scalb(3, -2) ))
print -- $(( j0(0) )) $(( j1(0) )) $(( jn(2, 0) ))
(( y0(1) == yn(0, 1) && y1(1) == yn(1, 1) )) && print bessel
print -- $(( copysign(0, -1) )) $(( nextafter(0, 1) )) $(( nextafter(1, 2) ))
print -- $(( 1.e16 )) $(( 1e-5 )) $(( acosh(0) )) $(( atanh(1) ))
( (( sin() )) )
print -- "missing:$?"
( (( copysign(1, 2, 3) )) )
print -- "extra:$?"
seed=123456789abc
print -- $(( rand48(seed) )) "$seed"
print -- $(( rand48(seed) )) "$seed"
