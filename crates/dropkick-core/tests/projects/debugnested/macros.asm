#import "inner.asm"
.macro outer(v) {
    inner(v)
}
