package dev.rustforgex.jmh;

import dev.rustforgex.bridge.FakeNativeBridge;
import dev.rustforgex.instrument.ProbeSink;
import dev.rustforgex.instrument.RfxProbes;
import org.openjdk.jmh.annotations.Benchmark;
import org.openjdk.jmh.annotations.BenchmarkMode;
import org.openjdk.jmh.annotations.Fork;
import org.openjdk.jmh.annotations.Level;
import org.openjdk.jmh.annotations.Measurement;
import org.openjdk.jmh.annotations.Mode;
import org.openjdk.jmh.annotations.OperationsPerInvocation;
import org.openjdk.jmh.annotations.OutputTimeUnit;
import org.openjdk.jmh.annotations.Param;
import org.openjdk.jmh.annotations.Scope;
import org.openjdk.jmh.annotations.Setup;
import org.openjdk.jmh.annotations.State;
import org.openjdk.jmh.annotations.TearDown;
import org.openjdk.jmh.annotations.Warmup;
import org.openjdk.jmh.infra.Blackhole;

import java.nio.ByteBuffer;
import java.nio.ByteOrder;
import java.util.Arrays;
import java.util.concurrent.TimeUnit;

/**
 * T-131 : coût par appel d'une sonde, selon son niveau (C-04, PARTIE 5.4). Décision :
 * ADR-092.
 *
 * <p>Une invocation fait {@value #CALLS} appels sondés répartis sur {@value #PROBES} sondes,
 * puis vide le tampon : un lot par « tick », comme en jeu. Le coût d'une sonde est l'écart
 * entre {@link #probed} et {@link #unprobed}. Le pont est simulé : ce que le natif fait des
 * enregistrements n'est pas compté.
 */
@BenchmarkMode(Mode.AverageTime)
@OutputTimeUnit(TimeUnit.NANOSECONDS)
@Fork(3)
@Warmup(iterations = 5, time = 1)
@Measurement(iterations = 5, time = 1)
public class ProbeCostBenchmark {

    /** Appels sondés par invocation ; leurs enregistrements tiennent dans le tampon. */
    static final int CALLS = 1_000;

    /** Sondes distinctes appelées à tour de rôle. */
    static final int PROBES = 64;

    /** Sans sonde : la boucle et le vidage d'un tampon vide. */
    @State(Scope.Thread)
    public static class Plain {
        ProbeSink sink;

        @Setup(Level.Trial)
        public void setUp() {
            sink = new ProbeSink(new Bridge(), FakeNativeBridge.HANDLE);
        }
    }

    /** Sondes installées au niveau demandé. */
    @State(Scope.Thread)
    public static class Armed {
        /** 0 éteinte, 1 COUNTER, 2 TIMED, 3 DEEP. */
        @Param({"0", "1", "2", "3"})
        byte level;

        ProbeSink sink;

        @Setup(Level.Trial)
        public void setUp() {
            sink = new ProbeSink(new Bridge(), FakeNativeBridge.HANDLE);
            byte[] levels = new byte[PROBES];
            Arrays.fill(levels, level);
            RfxProbes.install(sink, levels);
        }

        /** Une mesure qui aurait pris le chemin d'écartement ne mesurerait pas la sonde. */
        @TearDown(Level.Trial)
        public void check() {
            boolean wrote = sink.recordsWritten() > 0;
            if (sink.recordsDropped() != 0 || wrote != (level != 0)) {
                throw new IllegalStateException("niveau " + level + " : "
                        + sink.recordsWritten() + " écrits, "
                        + sink.recordsDropped() + " écartés");
            }
            RfxProbes.uninstall();
        }
    }

    private static final class Bridge extends FakeNativeBridge {
        private final ByteBuffer buffer =
                ByteBuffer.allocateDirect(64 * 1024).order(ByteOrder.LITTLE_ENDIAN);

        @Override
        public ByteBuffer probeBufferAcquire(long handle, int threadId) {
            return buffer;
        }
    }

    @Benchmark
    @OperationsPerInvocation(CALLS)
    public int unprobed(Plain state, Blackhole blackhole) {
        for (int i = 0; i < CALLS; i++) {
            blackhole.consume(i & (PROBES - 1));
        }
        return state.sink.flush();
    }

    /** Les deux lectures d'horloge qu'une sonde chronométrée ne peut pas éviter. */
    @Benchmark
    @OperationsPerInvocation(CALLS)
    public int clockPair(Plain state, Blackhole blackhole) {
        for (int i = 0; i < CALLS; i++) {
            long entry = System.nanoTime();
            blackhole.consume(i & (PROBES - 1));
            blackhole.consume(System.nanoTime() - entry);
        }
        return state.sink.flush();
    }

    @Benchmark
    @OperationsPerInvocation(CALLS)
    public int probed(Armed state, Blackhole blackhole) {
        for (int i = 0; i < CALLS; i++) {
            int probe = i & (PROBES - 1);
            long entry = RfxProbes.enter(probe);
            try {
                blackhole.consume(probe);
            } finally {
                RfxProbes.exit(probe, entry);
            }
        }
        return state.sink.flush();
    }
}
