.macro Copy(address) {
    lda address
    sta $d020
}
