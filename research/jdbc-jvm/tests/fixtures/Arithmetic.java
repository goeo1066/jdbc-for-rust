public final class Arithmetic {
    public static int answer() {
        int a = 6;
        int b = 7;
        return a * b;
    }
    public static int overflow() {
        int a = 32767;
        return a * a * a;
    }
    public static int unsupported() {
        return Math.abs(-1);
    }
    public static void main(String[] args) {
        System.out.println(answer());
        System.out.println(overflow());
    }
}
