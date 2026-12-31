package app.yoru.phone;

import java.io.ByteArrayOutputStream;
import java.math.BigInteger;
import java.nio.ByteBuffer;
import java.nio.charset.StandardCharsets;
import java.security.AlgorithmParameters;
import java.security.GeneralSecurityException;
import java.security.KeyFactory;
import java.security.PrivateKey;
import java.security.interfaces.ECPublicKey;
import java.security.spec.ECGenParameterSpec;
import java.security.spec.ECParameterSpec;
import java.security.spec.ECPoint;
import java.security.spec.ECPublicKeySpec;
import java.util.Arrays;
import javax.crypto.Cipher;
import javax.crypto.KeyAgreement;
import javax.crypto.Mac;
import javax.crypto.spec.GCMParameterSpec;
import javax.crypto.spec.SecretKeySpec;

final class Sealed {
    static final String CURVE = "secp256r1";
    static final int POINT = 65;
    static final int AUTH = 16;
    private static final int COORDINATE = 32;
    private static final int SALT = 16;
    private static final int TAG = 16;
    private static final int KEY = 16;
    private static final int NONCE = 12;
    private static final byte UNCOMPRESSED = 4;
    private static final byte LAST = 2;

    private Sealed() {}

    static byte[] point(ECPublicKey key) {
        byte[] point = new byte[POINT];
        point[0] = UNCOMPRESSED;
        fill(point, 1, key.getW().getAffineX());
        fill(point, 1 + COORDINATE, key.getW().getAffineY());
        return point;
    }

    private static void fill(byte[] into, int at, BigInteger number) {
        byte[] bytes = number.toByteArray();
        int extra = Math.max(0, bytes.length - COORDINATE);
        int length = bytes.length - extra;
        System.arraycopy(bytes, extra, into, at + COORDINATE - length, length);
    }

    static byte[] open(byte[] message, PrivateKey mine, byte[] myPoint, byte[] auth) throws GeneralSecurityException {
        ByteBuffer rest = ByteBuffer.wrap(message);
        if (rest.remaining() < SALT + Integer.BYTES + 1 + POINT + TAG + 1) {
            throw new GeneralSecurityException("the message is too short");
        }
        byte[] salt = take(rest, SALT);
        int record = rest.getInt();
        int named = rest.get() & 0xff;
        if (named != POINT || rest.remaining() - named > record) {
            throw new GeneralSecurityException("the message has another shape");
        }
        byte[] theirs = take(rest, POINT);
        byte[] sealed = take(rest, rest.remaining());

        KeyAgreement agreement = KeyAgreement.getInstance("ECDH");
        agreement.init(mine);
        agreement.doPhase(key(theirs), true);
        byte[] info = join("WebPush: info\0".getBytes(StandardCharsets.US_ASCII), myPoint, theirs);
        byte[] secret = expand(mac(auth, agreement.generateSecret()), info, COORDINATE);
        byte[] drawn = mac(salt, secret);
        byte[] key = expand(drawn, "Content-Encoding: aes128gcm\0".getBytes(StandardCharsets.US_ASCII), KEY);
        byte[] nonce = expand(drawn, "Content-Encoding: nonce\0".getBytes(StandardCharsets.US_ASCII), NONCE);

        Cipher cipher = Cipher.getInstance("AES/GCM/NoPadding");
        cipher.init(Cipher.DECRYPT_MODE, new SecretKeySpec(key, "AES"), new GCMParameterSpec(TAG * Byte.SIZE, nonce));
        byte[] padded = cipher.doFinal(sealed);
        int end = padded.length - 1;
        while (end > 0 && padded[end] == 0) {
            end--;
        }
        if (end < 0 || padded[end] != LAST) {
            throw new GeneralSecurityException("the message has no end");
        }
        return Arrays.copyOf(padded, end);
    }

    private static ECPublicKey key(byte[] point) throws GeneralSecurityException {
        if (point[0] != UNCOMPRESSED) {
            throw new GeneralSecurityException("the sender's key has another shape");
        }
        AlgorithmParameters curve = AlgorithmParameters.getInstance("EC");
        curve.init(new ECGenParameterSpec(CURVE));
        ECPoint place = new ECPoint(
                new BigInteger(1, Arrays.copyOfRange(point, 1, 1 + COORDINATE)),
                new BigInteger(1, Arrays.copyOfRange(point, 1 + COORDINATE, POINT)));
        ECPublicKeySpec whole = new ECPublicKeySpec(place, curve.getParameterSpec(ECParameterSpec.class));
        return (ECPublicKey) KeyFactory.getInstance("EC").generatePublic(whole);
    }

    private static byte[] take(ByteBuffer from, int length) {
        byte[] bytes = new byte[length];
        from.get(bytes);
        return bytes;
    }

    private static byte[] join(byte[]... parts) {
        ByteArrayOutputStream whole = new ByteArrayOutputStream();
        for (byte[] part : parts) {
            whole.write(part, 0, part.length);
        }
        return whole.toByteArray();
    }

    private static byte[] mac(byte[] key, byte[] data) throws GeneralSecurityException {
        Mac mac = Mac.getInstance("HmacSHA256");
        mac.init(new SecretKeySpec(key, "HmacSHA256"));
        return mac.doFinal(data);
    }

    private static byte[] expand(byte[] key, byte[] info, int length) throws GeneralSecurityException {
        return Arrays.copyOf(mac(key, join(info, new byte[] {1})), length);
    }
}
