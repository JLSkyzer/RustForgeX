package dev.rustforgex.analysis;

import java.io.ByteArrayInputStream;
import java.io.ByteArrayOutputStream;
import java.io.DataInputStream;
import java.io.DataOutputStream;
import java.io.IOException;
import java.nio.ByteBuffer;
import java.nio.file.AtomicMoveNotSupportedException;
import java.nio.file.Files;
import java.nio.file.Path;
import java.nio.file.StandardCopyOption;
import java.security.MessageDigest;
import java.security.NoSuchAlgorithmException;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.HashSet;
import java.util.List;
import java.util.Set;
import java.util.zip.GZIPInputStream;
import java.util.zip.GZIPOutputStream;

/**
 * Le résultat de la lecture des classes, gardé d'un lancement à l'autre (C-07, ADR-100).
 * Maturité : {@code EXPERIMENTAL}.
 *
 * <p>Fichier : magie, version, empreinte du contenu de l'installation, longueur, charge
 * compressée, puis le SHA-256 de tout ce qui précède. Il n'est rendu que si chaque octet
 * est le bon et l'empreinte exacte (R-210, R-360) ; sinon il n'existe pas.
 */
final class HierarchyCache {

    /** Un lot tel qu'il a été transmis au natif. */
    record Batch(int classes, byte[] cbor) { }

    /** Tout ce que la lecture des classes a appris. */
    record Scan(List<Batch> batches, long unreadable, long definers, List<String> definerNames,
            Set<String> mixinTargets) { }

    /** Ce qu'une consultation a trouvé. */
    enum Outcome {
        /** Le fichier est intact et porte la bonne empreinte. */
        HIT,
        /** Rien à lire : pas de fichier, ou le système n'a pas voulu le donner. */
        ABSENT,
        /** Un fichier intact, mais d'un autre contenu ou d'un autre format. */
        STALE,
        /** Un fichier abîmé, ou que nous n'avons pas pu écrire ainsi (R-542). */
        CORRUPT
    }

    /** Le résultat d'une consultation ; {@code scan} n'existe que pour {@link Outcome#HIT}. */
    record Lookup(Outcome outcome, Scan scan) { }

    /** Taille de fichier lue au plus (R-362). */
    static final long MAX_FILE_BYTES = 64L << 20;

    /** Charge décompressée au plus : une archive piégée ne remplit pas le tas. */
    private static final int MAX_PAYLOAD_BYTES = 256 << 20;

    private static final int MAGIC = 0x52465848;
    private static final int VERSION = 1;
    private static final int HASH = 32;
    private static final int HEADER = 4 + 4 + HASH + 4;

    private HierarchyCache() {
        throw new AssertionError("classe utilitaire, non instanciable");
    }

    static Lookup read(Path file, byte[] key) {
        return read(file, key, MAX_FILE_BYTES);
    }

    static Lookup read(Path file, byte[] key, long maxBytes) {
        byte[] all;
        try {
            if (!Files.isRegularFile(file)) {
                return miss(Outcome.ABSENT);
            }
            if (Files.size(file) > maxBytes) {
                return miss(Outcome.CORRUPT);
            }
            all = Files.readAllBytes(file);
        } catch (IOException | RuntimeException e) {
            // Rien ne prouve que le fichier soit mauvais : il n'est pas effacé.
            return miss(Outcome.ABSENT);
        }
        try {
            if (all.length < HEADER + HASH) {
                return miss(Outcome.CORRUPT);
            }
            int end = all.length - HASH;
            MessageDigest digest = sha256();
            digest.update(all, 0, end);
            if (!MessageDigest.isEqual(digest.digest(), Arrays.copyOfRange(all, end, all.length))) {
                return miss(Outcome.CORRUPT);
            }
            ByteBuffer header = ByteBuffer.wrap(all, 0, HEADER);
            if (header.getInt() != MAGIC) {
                return miss(Outcome.CORRUPT);
            }
            if (header.getInt() != VERSION) {
                return miss(Outcome.STALE);
            }
            byte[] stored = new byte[HASH];
            header.get(stored);
            if (!MessageDigest.isEqual(stored, key)) {
                return miss(Outcome.STALE);
            }
            if (header.getInt() != end - HEADER) {
                return miss(Outcome.CORRUPT);
            }
            try (GZIPInputStream gzip = new GZIPInputStream(
                    new ByteArrayInputStream(all, HEADER, end - HEADER))) {
                byte[] payload = gzip.readNBytes(MAX_PAYLOAD_BYTES + 1);
                return payload.length > MAX_PAYLOAD_BYTES
                        ? miss(Outcome.CORRUPT)
                        : new Lookup(Outcome.HIT, decode(payload));
            }
        } catch (IOException | RuntimeException e) {
            return miss(Outcome.CORRUPT);
        }
    }

    private static Lookup miss(Outcome outcome) {
        return new Lookup(outcome, null);
    }

    /** Écrit à côté puis renomme : un lecteur ne voit jamais un fichier à moitié (R-361). */
    static void write(Path file, byte[] key, Scan scan) throws IOException {
        ByteArrayOutputStream compressed = new ByteArrayOutputStream();
        try (DataOutputStream out =
                new DataOutputStream(new GZIPOutputStream(compressed))) {
            encode(out, scan);
        }
        byte[] payload = compressed.toByteArray();
        ByteBuffer all = ByteBuffer.allocate(HEADER + payload.length + HASH);
        all.putInt(MAGIC).putInt(VERSION).put(key, 0, HASH).putInt(payload.length).put(payload);
        MessageDigest digest = sha256();
        digest.update(all.array(), 0, all.position());
        all.put(digest.digest());
        if (all.capacity() > MAX_FILE_BYTES) {
            throw new IOException("hiérarchie trop grande pour être gardée : "
                    + all.capacity() + " octets");
        }
        Files.createDirectories(file.getParent());
        Path temporary = file.resolveSibling(file.getFileName() + ".tmp");
        try {
            Files.write(temporary, all.array());
            try {
                Files.move(temporary, file, StandardCopyOption.ATOMIC_MOVE,
                        StandardCopyOption.REPLACE_EXISTING);
            } catch (AtomicMoveNotSupportedException e) {
                Files.move(temporary, file, StandardCopyOption.REPLACE_EXISTING);
            }
        } finally {
            Files.deleteIfExists(temporary);
        }
    }

    private static void encode(DataOutputStream out, Scan scan) throws IOException {
        out.writeLong(scan.unreadable());
        out.writeLong(scan.definers());
        writeNames(out, scan.definerNames());
        writeNames(out, scan.mixinTargets().stream().sorted().toList());
        out.writeInt(scan.batches().size());
        for (Batch batch : scan.batches()) {
            out.writeInt(batch.classes());
            out.writeInt(batch.cbor().length);
            out.write(batch.cbor());
        }
    }

    private static Scan decode(byte[] payload) throws IOException {
        DataInputStream in = new DataInputStream(new ByteArrayInputStream(payload));
        long unreadable = in.readLong();
        long definers = in.readLong();
        List<String> definerNames = readNames(in);
        Set<String> mixinTargets = new HashSet<>(readNames(in));
        int count = length(in);
        List<Batch> batches = new ArrayList<>();
        for (int index = 0; index < count; index++) {
            int classes = in.readInt();
            byte[] cbor = new byte[length(in)];
            in.readFully(cbor);
            batches.add(new Batch(classes, cbor));
        }
        if (in.read() >= 0) {
            throw new IOException("octets en trop");
        }
        return new Scan(batches, unreadable, definers, definerNames, mixinTargets);
    }

    private static void writeNames(DataOutputStream out, List<String> names) throws IOException {
        out.writeInt(names.size());
        for (String name : names) {
            out.writeUTF(name);
        }
    }

    private static List<String> readNames(DataInputStream in) throws IOException {
        int count = length(in);
        List<String> names = new ArrayList<>();
        for (int index = 0; index < count; index++) {
            names.add(in.readUTF());
        }
        return names;
    }

    /** Une longueur plausible : jamais plus que ce qui reste à lire. */
    private static int length(DataInputStream in) throws IOException {
        int value = in.readInt();
        if (value < 0 || value > in.available()) {
            throw new IOException("longueur invalide : " + value);
        }
        return value;
    }

    static MessageDigest sha256() {
        try {
            return MessageDigest.getInstance("SHA-256");
        } catch (NoSuchAlgorithmException e) {
            throw new AssertionError("SHA-256 est exigé de toute JVM", e);
        }
    }
}
